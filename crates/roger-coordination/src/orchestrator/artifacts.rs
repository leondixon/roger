use crate::runtime::oneshot;
use super::media_snapshot;
use super::runner::resolve_task_workspace;
use super::store::{self, UpdateOrchArtifactParams};
use super::types::{
    cap_text, compact_single_line, OrchArtifact, OrchArtifactAnnotation, OrchEvent, OrchTask,
};
use super::workspace_files::{
    is_media_artifact_path, read_text_file, resolve_safe_workspace_path, write_safe_workspace_text,
    SafeFileError, SafeReadFileResponse, MAX_PREVIEW_BYTES,
};
use crate::state::AppState;
use crate::models::Attachment;
use crate::workspace::markdown_files;
use axum::http::StatusCode;
use serde_json::{json, Value};
use std::path::{Component, Path as FsPath, PathBuf};

/// Dedicated CSP for isolated HTML mockup previews served over HTTP so `<iframe sandbox="allow-scripts">`
/// does not inherit the parent app's strict `script-src 'self'` policy (which blocks inline `<script>`
/// inside `iframe[srcdoc]`). Enforces an opaque origin (`sandbox allow-scripts`, no `allow-same-origin`)
/// and blocks fetch, XHR and WebSocket (`connect-src 'none'`). Remote scripts, styles, images and
/// fonts still load, so it does not stop a mockup from sending data out in their URLs.
pub(crate) const MOCKUP_PREVIEW_CSP: &str = "sandbox allow-scripts; default-src 'none'; script-src 'unsafe-inline' 'unsafe-eval' data: blob: http: https:; style-src 'unsafe-inline' data: blob: http: https:; img-src data: blob: http: https:; media-src data: blob: http: https:; font-src data: blob: http: https:; connect-src 'none'";


fn sanitize_bridge_nonce(raw: Option<&str>) -> String {
    raw.unwrap_or("")
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .take(64)
        .collect()
}


pub(super) fn escape_html_text(input: &str) -> String {
    input
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}


fn build_design_bundle_html(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if !trimmed.starts_with('{') {
        return None;
    }
    let val: serde_json::Value = serde_json::from_str(trimmed).ok()?;
    let variants = val.get("variants")?.as_array()?;
    if variants.is_empty() {
        return None;
    }
    let title = val
        .get("title")
        .and_then(|v| v.as_str())
        .unwrap_or("Design Prototype");
    let shared_css = val
        .get("css")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let mut templates = String::new();
    for (idx, item) in variants.iter().enumerate() {
        let obj = item.as_object()?;
        let label = obj
            .get("label")
            .and_then(|v| v.as_str())
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("Variant");
        let vid = obj
            .get("id")
            .and_then(|v| v.as_str())
            .filter(|s| !s.trim().is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| format!("variant-{}", idx + 1));
        let v_html = obj.get("html").and_then(|v| v.as_str()).unwrap_or("");
        let v_css = obj.get("css").and_then(|v| v.as_str()).unwrap_or("");
        templates.push_str(&format!(
            "<template data-variant=\"{}\" data-variant-id=\"{}\">{}{}</template>\n",
            escape_html_text(label),
            escape_html_text(&vid),
            if v_css.is_empty() {
                String::new()
            } else {
                format!("<style>{v_css}</style>")
            },
            v_html
        ));
    }
    Some(format!(
        "<!DOCTYPE html><html lang=\"en\"><head><meta charset=\"UTF-8\"><meta name=\"viewport\" content=\"width=device-width,initial-scale=1.0\"><title>{}</title><style>:root{{color-scheme:dark;font-family:-apple-system,BlinkMacSystemFont,'Inter',sans-serif}}body{{margin:0;background:#101012;color:#eef0f2;min-height:100vh}}{}</style></head><body><div id=\"roger-variant-mount\"></div>{}</body></html>",
        escape_html_text(title),
        shared_css,
        templates
    ))
}


fn build_design_bridge_script(nonce: &str, variant: Option<&str>, mode: Option<&str>) -> String {
    let init_cfg = json!({
        "nonce": nonce,
        "variant": variant.unwrap_or(""),
        "mode": if mode == Some("annotate") { "annotate" } else { "interact" },
    });
    let init_json = serde_json::to_string(&init_cfg)
        .unwrap_or_else(|_| "{\"nonce\":\"\",\"variant\":\"\",\"mode\":\"interact\"}".to_string())
        .replace("</", "<\\/");
    format!(
        r#"<script data-roger-design-bridge>
(function() {{
  var cfg = {init_json};
  var NONCE = cfg.nonce || '';
  var mode = cfg.mode === 'annotate' ? 'annotate' : 'interact';
  var activeVariantId = '';
  var variants = [];
  var pins = [];
  var selectedPinId = null;
  var hoverEl = null;
  var focusTimer = null;
  var lastSelectionKey = '';

  var uiRoot = document.createElement('div');
  uiRoot.setAttribute('data-roger-bridge-ui', 'true');
  uiRoot.style.cssText = 'position:fixed;inset:0;pointer-events:none;z-index:2147483640;';

  var hoverBox = document.createElement('div');
  hoverBox.setAttribute('data-roger-bridge-ui', 'true');
  hoverBox.style.cssText = 'position:fixed;display:none;pointer-events:none;border:2px solid #d99b52;border-radius:4px;background:rgba(217,155,82,0.08);box-sizing:border-box;z-index:2147483641;';

  var hoverLabel = document.createElement('div');
  hoverLabel.setAttribute('data-roger-bridge-ui', 'true');
  hoverLabel.style.cssText = 'position:fixed;display:none;pointer-events:none;padding:2px 6px;border-radius:4px;background:#d99b52;color:#141210;font:600 10px/1.3 ui-monospace,SFMono-Regular,Menlo,monospace;white-space:nowrap;z-index:2147483642;max-width:260px;overflow:hidden;text-overflow:ellipsis;';

  var pinLayer = document.createElement('div');
  pinLayer.setAttribute('data-roger-bridge-ui', 'true');
  pinLayer.style.cssText = 'position:absolute;inset:0;pointer-events:none;z-index:2147483643;';

  function ensureBody() {{
    if (document.body) return document.body;
    if (document.documentElement) {{
      var b = document.createElement('body');
      document.documentElement.appendChild(b);
      return b;
    }}
    return null;
  }}

  function ensureUiMounted() {{
    var body = ensureBody();
    if (!body) return;
    if (!uiRoot.parentNode) body.appendChild(uiRoot);
    if (!hoverBox.parentNode) uiRoot.appendChild(hoverBox);
    if (!hoverLabel.parentNode) uiRoot.appendChild(hoverLabel);
    if (!pinLayer.parentNode) uiRoot.appendChild(pinLayer);
  }}

  function isBridgeNode(el) {{
    if (!el || el.nodeType !== 1) return false;
    return Boolean(el.closest && el.closest('[data-roger-bridge-ui]'));
  }}

  function slugify(s, fallback) {{
    var out = String(s || '').toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-+|-+$/g, '');
    return out || fallback;
  }}

  function collectVariants() {{
    var tpls = Array.prototype.slice.call(document.querySelectorAll('template[data-variant]'));
    variants = tpls.map(function(tpl, idx) {{
      var label = tpl.getAttribute('data-variant') || ('Variant ' + (idx + 1));
      var id = tpl.getAttribute('data-variant-id') || slugify(label, 'variant-' + (idx + 1));
      tpl.setAttribute('data-variant-id', id);
      return {{ id: id, label: label, tpl: tpl }};
    }});
    return variants;
  }}

  function getOrCreateMount() {{
    var mount = document.getElementById('roger-variant-mount');
    if (mount) return mount;
    mount = document.createElement('div');
    mount.id = 'roger-variant-mount';
    var body = ensureBody();
    if (body) {{
      body.insertBefore(mount, body.firstChild);
    }}
    return mount;
  }}

  function mountVariant(requestedId) {{
    collectVariants();
    if (variants.length === 0) {{
      activeVariantId = 'default';
      return;
    }}
    var target = variants[0];
    if (requestedId) {{
      for (var i = 0; i < variants.length; i++) {{
        if (variants[i].id === requestedId || variants[i].label === requestedId) {{
          target = variants[i];
          break;
        }}
      }}
    }}
    activeVariantId = target.id;
    var mount = getOrCreateMount();
    mount.innerHTML = '';
    var frag = document.importNode(target.tpl.content, true);
    mount.appendChild(frag);
    ensureUiMounted();
    renderPins();
  }}

  function post(type, payload) {{
    try {{
      var msg = Object.assign({{ type: type, nonce: NONCE }}, payload || {{}});
      window.parent.postMessage(msg, '*');
    }} catch (_) {{}}
  }}

  function computeSelector(el) {{
    if (!el || el.nodeType !== 1) return '';
    if (el.id && /^[A-Za-z][A-Za-z0-9_-]*$/.test(el.id)) {{
      return '#' + el.id;
    }}
    var dt = el.getAttribute('data-target') || el.getAttribute('data-testid');
    if (dt) {{
      var safeDt = String(dt).replace(/"/g, '\\"');
      return '[' + (el.hasAttribute('data-target') ? 'data-target' : 'data-testid') + '="' + safeDt + '"]';
    }}
    var parts = [];
    var cur = el;
    var depth = 0;
    while (cur && cur.nodeType === 1 && cur !== document.body && cur !== document.documentElement && depth < 5) {{
      var tag = cur.tagName.toLowerCase();
      if (cur.id && /^[A-Za-z][A-Za-z0-9_-]*$/.test(cur.id)) {{
        parts.unshift('#' + cur.id);
        break;
      }}
      var cls = Array.prototype.slice.call(cur.classList || []).filter(function(c) {{
        return /^[A-Za-z][A-Za-z0-9_-]*$/.test(c);
      }}).slice(0, 2);
      var seg = tag + (cls.length ? '.' + cls.join('.') : '');
      var parent = cur.parentElement;
      if (parent) {{
        var siblings = Array.prototype.filter.call(parent.children, function(s) {{
          return s.tagName === cur.tagName;
        }});
        if (siblings.length > 1) {{
          seg += ':nth-of-type(' + (siblings.indexOf(cur) + 1) + ')';
        }}
      }}
      parts.unshift(seg);
      cur = parent;
      depth++;
    }}
    return parts.join(' > ');
  }}

  function computeLabel(el) {{
    if (!el || el.nodeType !== 1) return 'Element';
    var explicit = el.getAttribute('data-target') || el.getAttribute('aria-label');
    if (explicit && explicit.trim()) return explicit.trim().slice(0, 64);
    var tag = el.tagName.toLowerCase();
    var text = (el.textContent || '').replace(/\s+/g, ' ').trim();
    if (text && text.length <= 42) return tag + ': ' + text;
    if (text) return tag + ': ' + text.slice(0, 39) + '…';
    if (el.classList && el.classList.length) return tag + '.' + el.classList[0];
    return tag;
  }}

  function renderHover(el, forceShow) {{
    if ((!forceShow && mode !== 'annotate') || !el || el === document.body || el === document.documentElement || isBridgeNode(el)) {{
      hoverBox.style.display = 'none';
      hoverLabel.style.display = 'none';
      return;
    }}
    var r = el.getBoundingClientRect();
    if (r.width < 2 || r.height < 2) {{
      hoverBox.style.display = 'none';
      hoverLabel.style.display = 'none';
      return;
    }}
    hoverBox.style.display = 'block';
    hoverBox.style.left = Math.max(0, r.left - 1) + 'px';
    hoverBox.style.top = Math.max(0, r.top - 1) + 'px';
    hoverBox.style.width = (r.width + 2) + 'px';
    hoverBox.style.height = (r.height + 2) + 'px';

    hoverLabel.textContent = computeLabel(el);
    hoverLabel.style.display = 'block';
    hoverLabel.style.left = Math.max(4, Math.min(window.innerWidth - 180, r.left)) + 'px';
    var labelTop = r.top > 24 ? r.top - 22 : Math.min(window.innerHeight - 24, r.bottom + 4);
    hoverLabel.style.top = Math.max(4, labelTop) + 'px';
  }}

  function isEditableOrBridge(node) {{
    if (!node) return false;
    var el = node.nodeType === 1 ? node : node.parentElement;
    if (!el) return false;
    if (isBridgeNode(el)) return true;
    return Boolean(el.closest && el.closest('input, textarea, [contenteditable="true"], [contenteditable=""]'));
  }}

  function extractHtmlSnippet(el) {{
    try {{
      var clone = el.cloneNode(true);
      if (clone.querySelectorAll) {{
        Array.prototype.slice.call(clone.querySelectorAll('[data-roger-bridge-ui]')).forEach(function(n) {{ n.remove(); }});
      }}
      return String(clone.outerHTML || '').replace(/\s+/g, ' ').trim().slice(0, 400);
    }} catch (_) {{
      return '';
    }}
  }}

  function extractTextSnippet(el) {{
    return String((el && (el.innerText || el.textContent)) || '').replace(/\s+/g, ' ').trim().slice(0, 240);
  }}

  function clearTextSelectionNotice() {{
    if (lastSelectionKey !== '') {{
      lastSelectionKey = '';
      post('roger:text-selection', {{ text: '', rect: null }});
    }}
  }}

  function reportTextSelection() {{
    if (mode !== 'interact') {{
      clearTextSelectionNotice();
      return;
    }}
    var sel = window.getSelection ? window.getSelection() : null;
    if (!sel || sel.rangeCount === 0 || sel.isCollapsed) {{
      clearTextSelectionNotice();
      return;
    }}
    var text = String(sel.toString() || '').replace(/\s+/g, ' ').trim();
    if (!text) {{
      clearTextSelectionNotice();
      return;
    }}
    var range = sel.getRangeAt(0);
    if (isEditableOrBridge(range.startContainer) || isEditableOrBridge(range.endContainer) || isEditableOrBridge(range.commonAncestorContainer)) {{
      clearTextSelectionNotice();
      return;
    }}
    var ancestor = range.commonAncestorContainer;
    var el = ancestor && ancestor.nodeType === 1 ? ancestor : (ancestor && ancestor.parentElement ? ancestor.parentElement : document.body);
    var r = range.getBoundingClientRect();
    if (!r || (r.width === 0 && r.height === 0)) {{
      clearTextSelectionNotice();
      return;
    }}
    var rect = {{
      left: Math.round(r.left),
      top: Math.round(r.top),
      right: Math.round(r.right),
      bottom: Math.round(r.bottom),
      width: Math.round(r.width),
      height: Math.round(r.height)
    }};
    var selector = computeSelector(el);
    var key = activeVariantId + '|' + selector + '|' + text + '|' + rect.left + ',' + rect.top + ',' + rect.width + ',' + rect.height;
    if (key === lastSelectionKey) return;
    lastSelectionKey = key;
    post('roger:text-selection', {{
      text: text.slice(0, 1000),
      selector: selector,
      elementLabel: computeLabel(el),
      variantId: activeVariantId,
      rect: rect
    }});
  }}

  function renderPins() {{
    ensureUiMounted();
    pinLayer.innerHTML = '';
    var vw = Math.max(1, window.innerWidth);
    var vh = Math.max(1, window.innerHeight);
    var activePins = pins.filter(function(p) {{
      if (p.status === 'resolved') return false;
      if (variants.length > 1 && p.variant_id && p.variant_id !== activeVariantId) return false;
      return true;
    }});
    activePins.forEach(function(p, idx) {{
      var x = (typeof p.x_pct === 'number' ? p.x_pct : 50) / 100 * vw;
      var y = (typeof p.y_pct === 'number' ? p.y_pct : 50) / 100 * vh;
      if (p.selector) {{
        try {{
          var target = document.querySelector(p.selector);
          if (target && !isBridgeNode(target)) {{
            var tr = target.getBoundingClientRect();
            if (tr.width > 0 && tr.height > 0) {{
              x = tr.left + tr.width * 0.5;
              y = tr.top + tr.height * 0.5;
            }}
          }}
        }} catch (_) {{}}
      }}
      x = Math.max(14, Math.min(vw - 14, x));
      y = Math.max(14, Math.min(vh - 14, y));

      var btn = document.createElement('button');
      btn.type = 'button';
      btn.setAttribute('data-roger-bridge-ui', 'true');
      btn.setAttribute('data-pin-id', p.id);
      btn.textContent = String(p.number || (idx + 1));
      var selected = selectedPinId && selectedPinId === p.id;
      btn.style.cssText = 'position:fixed;pointer-events:auto;left:' + Math.round(x) + 'px;top:' + Math.round(y) + 'px;transform:translate(-50%,-50%);width:24px;height:24px;border-radius:50% 50% 50% 4px;border:2px solid #141210;padding:0;cursor:pointer;font:700 11px/1 ui-sans-serif,system-ui,sans-serif;display:flex;align-items:center;justify-content:center;transition:transform 100ms ease;z-index:2147483644;' +
        (selected
          ? 'background:#ffffff;color:#141210;box-shadow:0 0 0 3px #d99b52,0 6px 16px rgba(0,0,0,0.5);'
          : 'background:#d99b52;color:#141210;box-shadow:0 4px 12px rgba(0,0,0,0.45);');
      btn.title = p.element_label ? (p.element_label + ': ' + (p.body || '')) : (p.body || 'Annotation');
      btn.addEventListener('click', function(ev) {{
        ev.preventDefault();
        ev.stopPropagation();
        selectedPinId = p.id;
        renderPins();
        post('roger:pin-select', {{ pinId: p.id }});
      }});
      pinLayer.appendChild(btn);
    }});
  }}

  function setMode(nextMode) {{
    mode = nextMode === 'annotate' ? 'annotate' : 'interact';
    if (document.documentElement) {{
      document.documentElement.style.cursor = mode === 'annotate' ? 'crosshair' : '';
    }}
    if (mode !== 'annotate') {{
      hoverEl = null;
      hoverBox.style.display = 'none';
      hoverLabel.style.display = 'none';
    }} else {{
      clearTextSelectionNotice();
    }}
  }}

  function applyLiveHtml(html, nextVariantId) {{
    try {{
      var parser = new DOMParser();
      var doc = parser.parseFromString(String(html || ''), 'text/html');
      if (doc.head) {{
        Array.prototype.slice.call(document.head.querySelectorAll('style[data-roger-live]')).forEach(function(n) {{ n.remove(); }});
        var incomingStyles = doc.head.querySelectorAll('style');
        if (incomingStyles.length > 0) {{
          Array.prototype.slice.call(document.head.querySelectorAll('style:not([data-roger-live])')).forEach(function(n) {{ n.remove(); }});
          Array.prototype.slice.call(incomingStyles).forEach(function(s) {{
            var copy = document.createElement('style');
            copy.setAttribute('data-roger-live', 'true');
            copy.textContent = s.textContent || '';
            document.head.appendChild(copy);
          }});
        }}
      }}
      if (doc.body) {{
        if (uiRoot.parentNode) uiRoot.parentNode.removeChild(uiRoot);
        document.body.innerHTML = doc.body.innerHTML;
        ensureUiMounted();
        var hasTpls = document.querySelectorAll('template[data-variant]').length > 0;
        if (hasTpls) {{
          mountVariant(nextVariantId || activeVariantId);
        }} else {{
          variants = [];
          activeVariantId = 'default';
          renderPins();
        }}
      }}
      post('roger:ready', {{
        variants: variants.map(function(v) {{ return {{ id: v.id, label: v.label }}; }}),
        activeVariantId: activeVariantId
      }});
    }} catch (_) {{}}
  }}

  document.addEventListener('mousemove', function(e) {{
    if (mode !== 'annotate') return;
    if (isBridgeNode(e.target)) return;
    hoverEl = e.target;
    renderHover(hoverEl);
  }}, true);

  document.addEventListener('click', function(e) {{
    if (mode !== 'annotate') return;
    if (isBridgeNode(e.target)) return;
    e.preventDefault();
    e.stopPropagation();
    var target = e.target && e.target.nodeType === 1 ? e.target : document.body;
    var r = target.getBoundingClientRect();
    var vw = Math.max(1, window.innerWidth);
    var vh = Math.max(1, window.innerHeight);
    var xPct = Math.round(Math.max(0, Math.min(100, (e.clientX / vw) * 100)) * 10) / 10;
    var yPct = Math.round(Math.max(0, Math.min(100, (e.clientY / vh) * 100)) * 10) / 10;
    post('roger:pin-click', {{
      variantId: activeVariantId,
      selector: computeSelector(target),
      elementLabel: computeLabel(target),
      xPct: xPct,
      yPct: yPct,
      textSnippet: extractTextSnippet(target),
      htmlSnippet: extractHtmlSnippet(target),
      rect: {{
        x: Math.round(r.left),
        y: Math.round(r.top),
        width: Math.round(r.width),
        height: Math.round(r.height)
      }}
    }});
  }}, true);

  document.addEventListener('mouseup', function() {{
    setTimeout(reportTextSelection, 0);
  }}, true);
  document.addEventListener('keyup', function() {{
    reportTextSelection();
  }}, true);
  document.addEventListener('selectionchange', function() {{
    reportTextSelection();
  }});

  window.addEventListener('scroll', function() {{
    renderPins();
    if (hoverEl && mode === 'annotate') renderHover(hoverEl);
    clearTextSelectionNotice();
  }}, true);
  window.addEventListener('resize', function() {{
    renderPins();
    if (hoverEl && mode === 'annotate') renderHover(hoverEl);
    clearTextSelectionNotice();
  }});

  window.addEventListener('message', function(e) {{
    var data = e.data;
    if (!data || typeof data !== 'object') return;
    if (NONCE && data.nonce !== NONCE) return;
    switch (data.type) {{
      case 'roger:set-mode':
        setMode(data.mode);
        break;
      case 'roger:set-variant':
        clearTextSelectionNotice();
        mountVariant(data.variantId);
        post('roger:variant-changed', {{ activeVariantId: activeVariantId }});
        break;
      case 'roger:sync-pins':
        pins = Array.isArray(data.pins) ? data.pins : [];
        selectedPinId = data.selectedPinId || null;
        renderPins();
        break;
      case 'roger:focus-pin':
        selectedPinId = data.pinId || null;
        for (var i = 0; i < pins.length; i++) {{
          if (pins[i].id === selectedPinId && pins[i].selector) {{
            try {{
              var el = document.querySelector(pins[i].selector);
              if (el && el.scrollIntoView) el.scrollIntoView({{ behavior: 'smooth', block: 'center' }});
            }} catch (_) {{}}
            break;
          }}
        }}
        renderPins();
        break;
      case 'roger:focus-selector':
        if (data.selector) {{
          try {{
            var focusEl = document.querySelector(data.selector);
            if (focusEl && !isBridgeNode(focusEl)) {{
              if (focusEl.scrollIntoView) focusEl.scrollIntoView({{ behavior: 'smooth', block: 'center' }});
              renderHover(focusEl, true);
              if (focusTimer) clearTimeout(focusTimer);
              focusTimer = setTimeout(function() {{
                focusTimer = null;
                if (mode !== 'annotate') {{
                  hoverBox.style.display = 'none';
                  hoverLabel.style.display = 'none';
                }} else if (hoverEl) {{
                  renderHover(hoverEl);
                }}
              }}, 1600);
            }}
          }} catch (_) {{}}
        }}
        break;
      case 'roger:apply-live-html':
        applyLiveHtml(data.html, data.variantId);
        break;
    }}
  }});

  function boot() {{
    ensureUiMounted();
    try {{
      mountVariant(cfg.variant || null);
    }} catch (_) {{}}
    setMode(mode);
    post('roger:ready', {{
      variants: variants.map(function(v) {{ return {{ id: v.id, label: v.label }}; }}),
      activeVariantId: activeVariantId
    }});
  }}

  if (document.readyState === 'loading') {{
    document.addEventListener('DOMContentLoaded', boot);
  }} else {{
    boot();
  }}
}})();
</script>"#
    )
}


fn skip_tag_end(bytes: &[u8], mut i: usize) -> usize {
    let mut quote: Option<u8> = None;
    while i < bytes.len() {
        let b = bytes[i];
        match quote {
            Some(q) => {
                if b == q {
                    quote = None;
                }
            }
            None => match b {
                b'"' | b'\'' => quote = Some(b),
                b'>' => return i + 1,
                _ => {}
            },
        }
        i += 1;
    }
    bytes.len()
}

fn is_tag_boundary(b: Option<u8>) -> bool {
    matches!(
        b,
        Some(b'>' | b'/' | b' ' | b'\t' | b'\n' | b'\r' | b'\x0c')
    )
}

fn starts_with_tag(bytes: &[u8], pos: usize, closing: bool, name: &[u8]) -> bool {
    let prefix = if closing { 2 } else { 1 };
    if bytes.get(pos) != Some(&b'<') {
        return false;
    }
    if closing && bytes.get(pos + 1) != Some(&b'/') {
        return false;
    }
    let start = pos + prefix;
    let end = start + name.len();
    let Some(slice) = bytes.get(start..end) else {
        return false;
    };
    slice.eq_ignore_ascii_case(name) && is_tag_boundary(bytes.get(end).copied())
}

fn find_raw_text_close(bytes: &[u8], mut i: usize, tag: &[u8]) -> usize {
    while i < bytes.len() {
        if bytes[i] == b'<' && starts_with_tag(bytes, i, true, tag) {
            return skip_tag_end(bytes, i + 2 + tag.len());
        }
        i += 1;
    }
    bytes.len()
}

fn find_top_level_closing_tag(html: &str, target: &[u8]) -> Option<usize> {
    let bytes = html.as_bytes();
    let mut i = 0;
    let mut template_depth: usize = 0;
    let mut last_match = None;
    while i < bytes.len() {
        if bytes[i] != b'<' {
            i += 1;
            continue;
        }
        if bytes[i..].starts_with(b"<!--") {
            if let Some(end) = html[i + 4..].find("-->") {
                i = i + 4 + end + 3;
            } else {
                break;
            }
            continue;
        }
        if starts_with_tag(bytes, i, false, b"template") {
            template_depth += 1;
            i = skip_tag_end(bytes, i + 9);
            continue;
        }
        if starts_with_tag(bytes, i, true, b"template") {
            template_depth = template_depth.saturating_sub(1);
            i = skip_tag_end(bytes, i + 10);
            continue;
        }
        let raw_tag = [b"script".as_slice(), b"style", b"textarea", b"title"]
            .into_iter()
            .find(|tag| starts_with_tag(bytes, i, false, tag));
        if let Some(tag) = raw_tag {
            let body_start = skip_tag_end(bytes, i + 1 + tag.len());
            i = find_raw_text_close(bytes, body_start, tag);
            continue;
        }
        if template_depth == 0 && starts_with_tag(bytes, i, true, target) {
            last_match = Some(i);
            i = skip_tag_end(bytes, i + 2 + target.len());
            continue;
        }
        i += 1;
    }
    last_match
}

pub(super) fn prepare_design_preview_html(
    raw: &str,
    variant: Option<&str>,
    nonce: Option<&str>,
    mode: Option<&str>,
) -> String {
    let clean_raw = raw.trim_start_matches('\u{feff}');
    let base_html = build_design_bundle_html(clean_raw).unwrap_or_else(|| clean_raw.to_string());
    let clean_nonce = sanitize_bridge_nonce(nonce);
    let bridge = build_design_bridge_script(&clean_nonce, variant, mode);
    let insert_at = find_top_level_closing_tag(&base_html, b"body")
        .or_else(|| find_top_level_closing_tag(&base_html, b"html"));
    if let Some(idx) = insert_at {
        let mut out = String::with_capacity(base_html.len() + bridge.len() + 2);
        out.push_str(&base_html[..idx]);
        out.push_str(&bridge);
        out.push_str(&base_html[idx..]);
        out
    } else {
        format!("{base_html}\n{bridge}")
    }
}


pub(super) fn artifact_html(state: &AppState, artifact: &OrchArtifact) -> Result<String, SafeFileError> {
    if let Some(content) = artifact.content.as_ref() {
        return Ok(content.clone());
    }
    let path = artifact.path.as_deref().ok_or_else(|| {
        SafeFileError::NotFound("Design artifact has no inline content or file path".to_string())
    })?;
    let task = store::get_task(&state.db, &artifact.task_id)
        .map_err(SafeFileError::Internal)?
        .ok_or_else(|| SafeFileError::NotFound("Task not found".to_string()))?;
    let (resolved, _) = resolve_artifact_file(state, &task, artifact, path)?;
    if is_media_artifact_path(&resolved.to_string_lossy()) {
        return Err(SafeFileError::BadRequest(format!("{path} is not a text file.")));
    }
    let failed = |e: std::io::Error| SafeFileError::Internal(format!("Failed to read file: {e}"));
    if std::fs::metadata(&resolved).map_err(failed)?.len() > MAX_PREVIEW_BYTES {
        return Err(SafeFileError::BadRequest(
            "This mockup is too large to preview".to_string(),
        ));
    }
    let bytes = std::fs::read(&resolved).map_err(failed)?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}


pub(super) fn local_artifact_file_path(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.contains('\0') {
        return None;
    }
    if let Some((scheme, rest)) = trimmed.split_once("://") {
        if scheme.eq_ignore_ascii_case("file") {
            let stripped = rest.strip_prefix("localhost").unwrap_or(rest);
            if !stripped.starts_with('/') {
                return None;
            }
            let decoded = markdown_files::percent_decode(stripped);
            if decoded.contains('\0') {
                return None;
            }
            return Some(decoded);
        }
        if !scheme.is_empty()
            && scheme
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
        {
            return None;
        }
    }
    Some(trimmed.to_string())
}


/// Resolves an artifact's own registered `path`: first inside the task workspace, or (for agent
/// scratch scripts such as `~/.gemini/.../scratch/*.sh`) as an explicit regular file path that
/// contains no traversal segments and passes sensitive-file checks.
pub(super) fn resolve_safe_artifact_file_path(
    workspace: &FsPath,
    registered_path: &str,
) -> Result<(PathBuf, String), SafeFileError> {
    let normalized = local_artifact_file_path(registered_path)
        .ok_or_else(|| SafeFileError::BadRequest("invalid artifact path".to_string()))?;

    match resolve_safe_workspace_path(workspace, &normalized) {
        Ok(found) => return Ok(found),
        Err(SafeFileError::Forbidden(_)) => {}
        Err(other) => return Err(other),
    }

    let req_path = FsPath::new(&normalized);
    if !req_path.is_absolute() {
        return Err(SafeFileError::Forbidden(
            "Relative artifact path escapes task workspace".to_string(),
        ));
    }
    for comp in req_path.components() {
        if matches!(comp, Component::ParentDir) {
            return Err(SafeFileError::Forbidden(
                "Path traversal is not allowed".to_string(),
            ));
        }
    }
    let canon = std::fs::canonicalize(req_path).map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            SafeFileError::NotFound(format!("File not found: {normalized}"))
        } else {
            SafeFileError::Internal(format!("Failed to access file: {e}"))
        }
    })?;
    if markdown_files::is_sensitive_file_path(&canon) {
        return Err(SafeFileError::Forbidden(
            "Access to sensitive system or credential files is blocked".to_string(),
        ));
    }
    let meta = std::fs::metadata(&canon)
        .map_err(|e| SafeFileError::Internal(format!("Failed to read file metadata: {e}")))?;
    if !meta.is_file() {
        return Err(SafeFileError::BadRequest(format!(
            "Not a regular file: {normalized}"
        )));
    }
    let display = canon.to_string_lossy().replace('\\', "/");
    Ok((canon, display))
}


/// The published file while it exists, otherwise the copy taken when it was published.
pub(super) fn resolve_artifact_file(
    state: &AppState,
    task: &OrchTask,
    artifact: &OrchArtifact,
    path: &str,
) -> Result<(PathBuf, String), SafeFileError> {
    let copy = || media_snapshot::existing(&state.db, artifact).map(|copy| (copy, path.to_string()));
    if media_snapshot::outlives_worktree(task, path) {
        if let Some(found) = copy() {
            return Ok(found);
        }
    }
    let settings = state.db.get_settings().unwrap_or_default();
    let workspace = resolve_task_workspace(state, task, &settings);
    resolve_safe_artifact_file_path(&workspace, path)
        .or_else(|err| match err {
            SafeFileError::Forbidden(_) | SafeFileError::BadRequest(_) => Err(err),
            _ => copy().ok_or(err),
        })
        .map_err(|err| plain_artifact_error(err, path))
}


pub(super) fn plain_artifact_error(err: SafeFileError, path: &str) -> SafeFileError {
    match err {
        SafeFileError::NotFound(_) => SafeFileError::NotFound(format!(
            "This file is no longer available. It was saved at {path}, but it has been moved or deleted and Roger has no copy."
        )),
        SafeFileError::Forbidden(_) => SafeFileError::Forbidden(format!(
            "Roger can't open {path}. It is outside this thread's folder or may hold passwords or keys."
        )),
        other => other,
    }
}


pub fn read_artifact_text(
    state: &AppState,
    task: &OrchTask,
    artifact: &OrchArtifact,
    path: &str,
) -> Result<SafeReadFileResponse, SafeFileError> {
    let (resolved, display_path) = resolve_artifact_file(state, task, artifact, path)?;
    if is_media_artifact_path(&resolved.to_string_lossy()) {
        return Err(SafeFileError::BadRequest(format!("{path} is not a text file.")));
    }
    read_text_file(&resolved, display_path)
}


/// Parses a Helium JSON reply like `{"cwd": "/abs/path"}` and returns the trimmed path if valid.
pub(super) fn parse_helium_cwd_response(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    let stripped = trimmed
        .strip_prefix("```json")
        .or_else(|| trimmed.strip_prefix("```"))
        .map(str::trim)
        .and_then(|s| s.strip_suffix("```"))
        .map(str::trim)
        .unwrap_or(trimmed);
    let start = stripped.find('{')?;
    let end = stripped.rfind('}')?;
    if end <= start {
        return None;
    }
    let val: serde_json::Value = serde_json::from_str(&stripped[start..=end]).ok()?;
    let cwd = val.get("cwd")?.as_str()?.trim();
    if cwd.is_empty() || cwd.contains('\0') {
        return None;
    }
    Some(cwd.to_string())
}


pub(super) fn collect_script_cwd_candidates(
    workspace: &FsPath,
    primary_repo: Option<&FsPath>,
    script_disk_path: Option<&FsPath>,
) -> Vec<String> {
    let mut out = Vec::new();
    let mut push_dir = |p: &FsPath| {
        if p.is_dir() {
            let s = p.to_string_lossy().to_string();
            if !out.contains(&s) {
                out.push(s);
            }
        }
    };
    push_dir(workspace);
    if let Some(repo) = primary_repo {
        push_dir(repo);
    }
    if let Some(sp) = script_disk_path.and_then(|p| p.parent()) {
        push_dir(sp);
    }
    if let Some(home) = dirs::home_dir() {
        push_dir(&home);
    }
    out
}


pub(super) async fn infer_script_cwd_with_helium(
    workspace: &FsPath,
    task: &OrchTask,
    artifact_title: &str,
    script_content: &str,
    candidates: &[String],
    settings: &crate::models::AppSettings,
    may_ask_model: bool,
) -> Option<String> {
    if !may_ask_model
        || std::env::var("ROGER_DISABLE_HELIUM_CWD")
            .ok()
            .is_some_and(|v| matches!(v.trim(), "1" | "true" | "yes"))
    {
        return None;
    }
    let system_prompt = "You select the best existing working directory (`cwd`) to execute a shell script for a developer task. Return ONLY compact JSON: {\"cwd\": \"/absolute/existing/path\"}. Prefer the task workspace / repo root unless the script clearly expects to run inside a specific subdirectory or the script's own folder. Never invent non-existent paths.";
    let snippet: String = script_content.chars().take(2400).collect();
    let user_prompt = format!(
        "Task: {}\nGoal: {}\nScript: {}\nCandidate directories (all exist):\n{}\n\nScript contents:\n```sh\n{}\n```\n\nReturn JSON {{\"cwd\": \"...\"}} choosing the best existing directory.",
        task.title,
        compact_single_line(&task.goal, 220),
        artifact_title,
        candidates
            .iter()
            .map(|c| format!("- {c}"))
            .collect::<Vec<_>>()
            .join("\n"),
        snippet
    );

    let raw = oneshot::run_helium_quick_prompt(
        workspace,
        system_prompt,
        &user_prompt,
        settings,
        4,
    )
    .await
    .ok()?;
    let picked = parse_helium_cwd_response(&raw)?;
    let path = FsPath::new(&picked);
    if path.is_absolute() && path.is_dir() {
        Some(picked)
    } else {
        None
    }
}


fn format_open_annotations_for_prompt(
    artifacts: &[OrchArtifact],
    annotations: &[OrchArtifactAnnotation],
) -> String {
    if annotations.is_empty() {
        return String::new();
    }
    let mut out = vec!["## Open Artifact Annotations".to_string()];
    for (idx, ann) in annotations.iter().enumerate() {
        let art_title = artifacts
            .iter()
            .find(|a| a.id == ann.artifact_id)
            .map(|a| a.title.as_str())
            .unwrap_or("Artifact");
        let loc = if ann.kind == "pin" {
            let mut bits = Vec::new();
            if let Some(ref v) = ann.variant_id {
                bits.push(format!("variant: {v}"));
            }
            if let Some(ref lbl) = ann.element_label {
                bits.push(lbl.clone());
            }
            if let Some(ref sel) = ann.selector {
                bits.push(format!("`{sel}`"));
            }
            bits.join(" · ")
        } else {
            let mut bits = Vec::new();
            if let Some(ref h) = ann.heading {
                bits.push(format!("§ {h}"));
            }
            if let Some(ref q) = ann.quote {
                bits.push(format!("\"{}\"", compact_single_line(q, 100)));
            }
            bits.join(" · ")
        };
        let body = if ann.body.is_empty() {
            "See attached files"
        } else {
            ann.body.as_str()
        };
        if loc.is_empty() {
            out.push(format!("{}. **{}**: {}", idx + 1, art_title, body));
        } else {
            out.push(format!(
                "{}. **{}** ({}): {}",
                idx + 1,
                art_title,
                loc,
                body
            ));
        }
        if !ann.attachments.is_empty() {
            let files: Vec<String> = ann
                .attachments
                .iter()
                .map(|a| format!("{} ({})", a.original_name, a.filename))
                .collect();
            out.push(format!("   Files: {}", files.join(", ")));
        }
    }
    out.join("\n")
}


type DecisionArtifactContext = (String, Vec<(String, Vec<String>)>, Vec<Attachment>);

pub(super) fn build_plan_approval_artifact_context(
    state: &AppState,
    task_id: &str,
    decision_id: &str,
) -> DecisionArtifactContext {
    let all_artifacts = store::list_artifacts(&state.db, Some(task_id)).unwrap_or_default();
    let linked: Vec<OrchArtifact> = all_artifacts
        .into_iter()
        .filter(|a| a.decision_id.as_deref() == Some(decision_id))
        .collect();
    let mut sections = Vec::new();
    let primary_spec = linked
        .iter()
        .find(|a| a.kind == "spec" && (a.edited_by_user || a.version > 1))
        .or_else(|| linked.iter().find(|a| a.kind == "doc" && (a.edited_by_user || a.version > 1)));
    if let Some(spec) = primary_spec {
        if let Some(ref content) = spec.content {
            if !content.trim().is_empty() {
                sections.push(format!(
                    "## User-Edited Plan Spec (v{} — authoritative)\n\n{}",
                    spec.version,
                    cap_text(content, 20_000)
                ));
            }
        }
    }
    let linked_ids: Vec<String> = linked.iter().map(|a| a.id.clone()).collect();
    let open_anns =
        store::list_open_annotations_for_artifacts(&state.db, &linked_ids).unwrap_or_default();
    let mut sent_groups: Vec<(String, Vec<String>)> = Vec::new();
    if !open_anns.is_empty() {
        sections.push(format_open_annotations_for_prompt(&linked, &open_anns));
        let mut by_art: std::collections::HashMap<String, Vec<String>> =
            std::collections::HashMap::new();
        for ann in &open_anns {
            by_art
                .entry(ann.artifact_id.clone())
                .or_default()
                .push(ann.id.clone());
        }
        sent_groups = by_art.into_iter().collect();
    }
    #[cfg(feature = "desktop")]
    let mut open_note_lines = Vec::new();
    #[cfg(feature = "desktop")]
    for art in &linked {
        let chats = store::list_artifact_side_chats(&state.db, &art.id).unwrap_or_default();
        for chat in chats.into_iter().filter(|c| c.status == "open") {
            let msgs =
                store::list_artifact_side_chat_messages(&state.db, &chat.id).unwrap_or_default();
            let user_msgs: Vec<&str> = msgs
                .iter()
                .filter(|m| m.role == "user" && !m.content.trim().is_empty())
                .map(|m| m.content.trim())
                .collect();
            if user_msgs.is_empty() {
                continue;
            }
            let anchor = chat
                .anchor
                .as_ref()
                .and_then(|q| q.text.as_deref())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|q| format!(" on “{}”", cap_text(q, 140)))
                .unwrap_or_default();
            open_note_lines.push(format!(
                "- **{}**{}: {}",
                art.title,
                anchor,
                cap_text(&user_msgs.join(" / "), 400)
            ));
        }
    }
    #[cfg(feature = "desktop")]
    if !open_note_lines.is_empty() {
        sections.push(format!(
            "## Unresolved Document Notes\n\n{}",
            open_note_lines.join("\n")
        ));
    }
    let files = open_anns.into_iter().flat_map(|a| a.attachments).collect();
    (sections.join("\n\n"), sent_groups, files)
}


pub(super) fn append_new_attachments(
    target: &mut Vec<Attachment>,
    extra: impl IntoIterator<Item = Attachment>,
) {
    for attachment in extra {
        if !target.iter().any(|a| a.id == attachment.id) {
            target.push(attachment);
        }
    }
}


pub(super) struct ArtifactUpdateResult {
    pub(super) artifact: OrchArtifact,
    pub(super) file_synced: bool,
    pub(super) file_sync_error: Option<String>,
}

pub(super) fn edit_artifact(
    state: &AppState,
    id: &str,
    title: Option<String>,
    content: Option<String>,
    metadata: Option<Value>,
    summary: Option<String>,
    sync_to_file: bool,
) -> Result<ArtifactUpdateResult, (StatusCode, String)> {
    let existing = store::get_artifact(&state.db, id)
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?
        .ok_or_else(|| (StatusCode::NOT_FOUND, "Artifact not found".to_string()))?;
    let updated = store::update_artifact(
        &state.db,
        id,
        UpdateOrchArtifactParams {
            title,
            content,
            metadata,
            author: "user".to_string(),
            summary: summary.or_else(|| Some("Edited by user".to_string())),
            ..Default::default()
        },
    )
    .map_err(|e| (StatusCode::BAD_REQUEST, e))?
    .ok_or_else(|| (StatusCode::NOT_FOUND, "Artifact not found".to_string()))?;

    let mut file_synced = false;
    let mut file_sync_error: Option<String> = None;
    if sync_to_file {
        if let (Some(ref path), Some(text)) = (existing.path, updated.content.as_ref()) {
            if let Ok(Some(task)) = store::get_task(&state.db, &updated.task_id) {
                let settings = state.db.get_settings().unwrap_or_default();
                let workspace = resolve_task_workspace(state, &task, &settings);
                match write_safe_workspace_text(&workspace, path, text) {
                    Ok(_) => file_synced = true,
                    Err(SafeFileError::BadRequest(m))
                    | Err(SafeFileError::Forbidden(m))
                    | Err(SafeFileError::NotFound(m))
                    | Err(SafeFileError::Internal(m)) => file_sync_error = Some(m),
                }
            }
        }
    }

    let task_title = store::get_task(&state.db, &updated.task_id)
        .ok()
        .flatten()
        .map(|t| t.title)
        .unwrap_or_default();
    state.orchestrator.publish_event(
        state,
        OrchEvent::ArtifactUpdated {
            artifact: updated.clone(),
            task_title,
            by_roger: false,
        },
    );

    Ok(ArtifactUpdateResult {
        artifact: updated,
        file_synced,
        file_sync_error,
    })
}

pub(super) fn restore_artifact_revision(
    state: &AppState,
    id: &str,
    version: i64,
) -> Result<OrchArtifact, (StatusCode, String)> {
    let updated = store::restore_artifact_revision(&state.db, id, version)
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?
        .ok_or_else(|| (StatusCode::NOT_FOUND, "Artifact or revision not found".to_string()))?;
    let task_title = store::get_task(&state.db, &updated.task_id)
        .ok()
        .flatten()
        .map(|t| t.title)
        .unwrap_or_default();
    state.orchestrator.publish_event(
        state,
        OrchEvent::ArtifactUpdated {
            artifact: updated.clone(),
            task_title,
            by_roger: false,
        },
    );
    Ok(updated)
}
