use roger_core::DiagramColors;
use serde_json::json;

const MERMAID: &str = include_str!("mermaid/mermaid-13.0.0.min.js");
const MERMAID_LICENCE: &str = include_str!("mermaid/LICENSE");

pub(super) const DIAGRAM_CSP: &str = "sandbox allow-scripts; default-src 'none'; \
    script-src 'unsafe-inline'; style-src 'unsafe-inline'; img-src data:; font-src data:; \
    connect-src 'none'; form-action 'none'; base-uri 'none'";

const STYLE: &str = r#"
  * { box-sizing: border-box; }
  html, body { margin: 0; height: 100%; overflow: hidden; }
  body { font: 12px -apple-system, BlinkMacSystemFont, system-ui, sans-serif; color: var(--text);
         background: var(--background); }
  #canvas { position: absolute; inset: 0; overflow: hidden; user-select: none; touch-action: none;
            outline: none; cursor: grab;
            background-image: radial-gradient(var(--border) 1px, transparent 1px);
            background-size: 20px 20px; }
  #canvas.dragging { cursor: grabbing; }
  #canvas:focus-visible { box-shadow: inset 0 0 0 2px var(--accent); }
  #layer { position: absolute; top: 0; left: 0; transform-origin: 0 0; }
  #layer svg { display: block; text-rendering: geometricPrecision;
               shape-rendering: geometricPrecision; }
  #layer .node rect, #layer .node polygon, #layer .node circle, #layer .node path
    { stroke-width: 1.35px; }
  #layer .cluster rect { rx: 10px; ry: 10px; stroke-width: 1.15px; }
  #layer .cluster-label .nodeLabel, #layer .cluster-label span, #layer .cluster-label text
    { font-weight: 600; letter-spacing: -0.01em; }
  #layer .flowchart-link, #layer .edgePath path.path { stroke-width: 1.5px; }
  #layer .edgeLabel { font-size: 12px; }
  [hidden] { display: none !important; }
  #loading { position: absolute; inset: 0; display: flex; align-items: center;
             justify-content: center; color: var(--muted); }
  #error { position: absolute; inset: 0; overflow: auto; padding: 14px 16px; display: flex;
           flex-direction: column; gap: 10px; user-select: text; cursor: default; }
  #error p { margin: 0; padding: 8px 11px; border: 1px solid var(--danger); border-radius: 8px;
             color: var(--danger); line-height: 1.45; }
  #error pre { margin: 0; padding: 10px 12px; border: 1px solid var(--border); border-radius: 8px;
               background: var(--surface); white-space: pre-wrap; word-break: break-word;
               font: 12px ui-monospace, Menlo, monospace; }
  .pill { position: absolute; bottom: 12px; border: 1px solid var(--border); border-radius: 999px;
          background: var(--surface); }
  #hint { left: 12px; padding: 4px 10px; color: var(--muted); font-size: 11px;
          pointer-events: none; }
  #controls { right: 12px; display: inline-flex; align-items: center; gap: 2px; padding: 3px 4px;
              cursor: default; }
  #controls button { height: 24px; min-width: 24px; padding: 0 7px; border: 0; border-radius: 999px;
                     background: transparent; color: var(--text); font: inherit; font-size: 11px;
                     cursor: pointer; }
  #controls button:hover:not(:disabled) { background: var(--border); }
  #controls button:disabled { opacity: 0.35; cursor: default; }
  #percent { min-width: 42px; font-variant-numeric: tabular-nums; }
  .sep { width: 1px; height: 12px; margin: 0 2px; background: var(--border); }
"#;

const SCRIPT: &str = r##"
(() => {
  const config = JSON.parse(document.getElementById('config').textContent);
  const root = document.documentElement;
  for (const [name, value] of Object.entries(config.colors)) {
    root.style.setProperty('--' + name, value);
  }

  const fontFamily =
    'Inter, -apple-system, BlinkMacSystemFont, "SF Pro Text", "SF Pro Display", system-ui, sans-serif';
  const themes = {
    dark: {
      primaryColor: '#20222a', primaryTextColor: '#f3f4f6', primaryBorderColor: '#6c77e0',
      secondaryColor: '#1b1d23', secondaryTextColor: '#eef0f2', secondaryBorderColor: '#454b60',
      tertiaryColor: '#252833', tertiaryTextColor: '#eef0f2', tertiaryBorderColor: '#454b60',
      lineColor: '#949cb0', defaultLinkColor: '#949cb0', textColor: '#eef0f2',
      nodeTextColor: '#f3f4f6', titleColor: '#f7f8f8', mainBkg: '#20222a', nodeBorder: '#52586e',
      clusterBkg: '#1b1d23', nestedBkg: '#16171c', clusterBorder: '#383d4e',
      edgeLabelBackground: '#16171b', labelBackground: '#16171b', noteBkgColor: '#252833',
      noteTextColor: '#eef0f2', noteBorderColor: '#4a5066', actorBkg: '#20222a',
      actorBorder: '#52586e', actorTextColor: '#f3f4f6', signalColor: '#a2a9ba',
      signalTextColor: '#f3f4f6'
    },
    light: {
      primaryColor: '#f4f5f8', primaryTextColor: '#17181c', primaryBorderColor: '#5e6ad2',
      secondaryColor: '#eceef3', secondaryTextColor: '#17181c', secondaryBorderColor: '#bcc2ce',
      tertiaryColor: '#e5e8ef', tertiaryTextColor: '#17181c', tertiaryBorderColor: '#bcc2ce',
      lineColor: '#5c6270', defaultLinkColor: '#5c6270', textColor: '#17181c',
      nodeTextColor: '#17181c', titleColor: '#08090a', mainBkg: '#f4f5f8', nodeBorder: '#aeb5c4',
      clusterBkg: '#f7f8fb', nestedBkg: '#eef0f5', clusterBorder: '#ccd1dc',
      edgeLabelBackground: '#ffffff', labelBackground: '#ffffff', noteBkgColor: '#eef0f5',
      noteTextColor: '#17181c', noteBorderColor: '#bcc2ce', actorBkg: '#f4f5f8',
      actorBorder: '#aeb5c4', actorTextColor: '#17181c', signalColor: '#4f535a',
      signalTextColor: '#17181c'
    }
  };

  const MIN_READABLE_SCALE = 0.72;
  const MIN_ZOOM = 0.2;
  const MAX_ZOOM = 3;
  const PAD = 24;

  const canvas = document.getElementById('canvas');
  const layer = document.getElementById('layer');
  const controls = document.getElementById('controls');
  const hint = document.getElementById('hint');
  const percent = document.getElementById('percent');
  const out = document.getElementById('zoom-out');
  const into = document.getElementById('zoom-in');

  let natW = 0, natH = 0, scale = 1, tx = 0, ty = 0;
  let touched = false, clipped = false, drag = null, ready = false;

  const report = (state, more) =>
    parent.postMessage({ type: 'roger:diagram', state, ...more }, '*');
  const clamp = (v, lo, hi) => Math.max(lo, Math.min(hi, v));
  const view = () => canvas.getBoundingClientRect();

  function draw() {
    layer.style.transform = `translate3d(${tx}px, ${ty}px, 0) scale(${scale})`;
    const shown = Math.round(scale * 100);
    percent.textContent = shown + '%';
    percent.setAttribute('aria-label', `Zoom ${shown}%, click to reset to 100%`);
    out.disabled = scale <= MIN_ZOOM + 0.01;
    into.disabled = scale >= MAX_ZOOM - 0.01;
    hint.hidden = !(ready && clipped && !touched);
    if (ready) report('zoom', { zoom: shown });
  }

  function fitScale() {
    const { width, height } = view();
    const availW = Math.max(80, width - PAD * 2);
    const availH = Math.max(80, height - PAD * 2);
    return clamp(Math.min(availW / natW, availH / natH, 1), MIN_ZOOM, 1);
  }

  function centre(s) {
    const { width, height } = view();
    scale = s;
    tx = Math.round((width - natW * s) / 2);
    ty = Math.round((height - natH * s) / 2);
  }

  function initialView() {
    const fit = fitScale();
    clipped = fit < MIN_READABLE_SCALE;
    centre(clipped ? MIN_READABLE_SCALE : fit);
    if (clipped) ty = PAD;
    draw();
  }

  function clampTo(nextTx, nextTy, s) {
    const { width, height } = view();
    const axis = (next, size, seen, keep) => {
      const scaled = size * s;
      const slack = Math.min(keep, scaled * 0.4);
      return scaled <= seen - PAD * 2
        ? clamp(next, PAD - slack, seen - PAD - scaled + slack)
        : clamp(next, seen - scaled - PAD, PAD);
    };
    return [axis(nextTx, natW, width, 140), axis(nextTy, natH, height, 100)];
  }

  function zoomTo(next, anchorX, anchorY) {
    if (!ready) return;
    touched = true;
    const { width, height } = view();
    const ax = anchorX ?? width / 2;
    const ay = anchorY ?? height / 2;
    const target = clamp(next, MIN_ZOOM, MAX_ZOOM);
    const ratio = target / scale;
    [tx, ty] = clampTo(ax - (ax - tx) * ratio, ay - (ay - ty) * ratio, target);
    scale = target;
    draw();
  }

  function fit() {
    if (!ready) return;
    touched = true;
    centre(fitScale());
    draw();
  }

  function actual(anchorX, anchorY) {
    if (!ready) return;
    if (anchorX !== undefined) return zoomTo(1, anchorX, anchorY);
    touched = true;
    const { height } = view();
    centre(1);
    if (natH > height - PAD * 2) ty = PAD;
    draw();
  }

  function panBy(dx, dy) {
    const [x, y] = clampTo(tx + dx, ty + dy, scale);
    if (Math.abs(x - tx) <= 0.25 && Math.abs(y - ty) <= 0.25) return;
    touched = true;
    tx = x;
    ty = y;
    draw();
  }

  const at = (e) => [e.clientX - view().left, e.clientY - view().top];

  canvas.addEventListener('wheel', (e) => {
    if (!ready) return;
    e.preventDefault();
    if (e.ctrlKey || e.metaKey) zoomTo(scale * Math.exp(-e.deltaY * 0.0045), ...at(e));
    else panBy(-e.deltaX, -e.deltaY);
  }, { passive: false });

  canvas.addEventListener('pointerdown', (e) => {
    if (e.button !== 0 || !ready || e.target.closest('#controls')) return;
    drag = { id: e.pointerId, x: e.clientX, y: e.clientY, tx, ty };
    canvas.classList.add('dragging');
    canvas.setPointerCapture(e.pointerId);
  });
  canvas.addEventListener('pointermove', (e) => {
    if (!drag || e.pointerId !== drag.id) return;
    const dx = e.clientX - drag.x;
    const dy = e.clientY - drag.y;
    if (Math.abs(dx) > 2 || Math.abs(dy) > 2) touched = true;
    [tx, ty] = clampTo(drag.tx + dx, drag.ty + dy, scale);
    draw();
  });
  const endDrag = (e) => {
    if (!drag || e.pointerId !== drag.id) return;
    drag = null;
    canvas.classList.remove('dragging');
  };
  canvas.addEventListener('pointerup', endDrag);
  canvas.addEventListener('pointercancel', endDrag);

  canvas.addEventListener('dblclick', (e) => {
    if (!ready || e.target.closest('#controls')) return;
    if (Math.abs(scale - 1) < 0.06 || fitScale() >= 0.98) fit();
    else actual(...at(e));
  });

  canvas.addEventListener('keydown', (e) => {
    if (!ready || e.metaKey || e.ctrlKey || e.altKey) return;
    const keys = {
      '+': () => zoomTo(scale * 1.2), '=': () => zoomTo(scale * 1.2),
      '-': () => zoomTo(scale / 1.2), '_': () => zoomTo(scale / 1.2),
      '0': fit, '1': () => actual(),
      ArrowLeft: () => panBy(56, 0), ArrowRight: () => panBy(-56, 0),
      ArrowUp: () => panBy(0, 56), ArrowDown: () => panBy(0, -56)
    };
    const run = keys[e.key];
    if (!run) return;
    e.preventDefault();
    run();
  });

  out.addEventListener('click', () => zoomTo(scale / 1.22));
  into.addEventListener('click', () => zoomTo(scale * 1.22));
  percent.addEventListener('click', () => actual());
  document.getElementById('zoom-fit').addEventListener('click', fit);
  window.addEventListener('message', (e) => {
    const data = e.data;
    if (!data || typeof data !== 'object' || data.type !== 'roger:diagram-zoom') return;
    if (data.action === 'in') zoomTo(scale * 1.22);
    else if (data.action === 'out') zoomTo(scale / 1.22);
    else if (data.action === 'reset') actual();
    else if (data.action === 'fit') fit();
    else if (data.action === 'set' && typeof data.scale === 'number') zoomTo(data.scale);
  });
  new ResizeObserver(() => {
    if (ready && !touched) initialView();
  }).observe(canvas);

  function showError(message) {
    document.getElementById('loading').hidden = true;
    document.getElementById('error').hidden = false;
    document.getElementById('message').textContent = message;
    document.getElementById('source').textContent = config.source;
    report('error', { message });
  }

  function fail(error) {
    const raw = error instanceof Error ? error.message : String(error ?? 'Unknown render error');
    const first = raw.split('\n').map((line) => line.trim()).find(Boolean);
    showError(!first
      ? 'Unable to render Mermaid diagram.'
      : 'Diagram syntax error: ' + (first.length > 180 ? first.slice(0, 179) + '\u2026' : first));
  }

  function mount(svg) {
    layer.innerHTML = svg;
    const element = layer.querySelector('svg');
    if (!element) return fail(new Error('Mermaid returned no drawing'));
    const box = (element.getAttribute('viewBox') ?? '').trim().split(/[\s,]+/).map(Number);
    let [w, h] = box.length === 4 && box[2] > 0 && box[3] > 0 ? [box[2], box[3]] : [0, 0];
    if (!w) {
      const measured = element.getBBox();
      [w, h] = measured.width > 0 ? [measured.width + 16, measured.height + 16] : [640, 360];
    }
    natW = Math.ceil(w);
    natH = Math.ceil(h);
    element.setAttribute('width', natW);
    element.setAttribute('height', natH);
    element.style.cssText += `;width:${natW}px;height:${natH}px;max-width:none;min-width:0`;
    ready = true;
    document.getElementById('loading').hidden = true;
    controls.hidden = false;
    initialView();
    report('ready', { width: natW, height: natH });
  }

  async function render() {
    if (!config.source.trim()) return showError('Empty diagram definition.');
    try {
      mermaid.initialize({
        startOnLoad: false,
        securityLevel: 'strict',
        suppressErrorRendering: true,
        darkMode: config.dark,
        theme: 'base',
        themeVariables: {
          ...themes[config.dark ? 'dark' : 'light'],
          darkMode: config.dark,
          background: 'transparent',
          fontFamily,
          fontSize: '14px'
        },
        flowchart: {
          curve: 'basis', padding: 14, nodeSpacing: 36, rankSpacing: 46, wrappingWidth: 220
        }
      });
      const { svg } = await mermaid.render('roger-diagram', config.source);
      mount(svg);
    } catch (error) {
      fail(error);
    }
  }

  render();
})();
"##;

pub(super) fn diagram_page(
    title: &str,
    source: &str,
    dark: bool,
    colors: &DiagramColors,
) -> String {
    // why: "<" inside the JSON could end the script element it sits in.
    let config = json!({ "source": source, "dark": dark, "colors": colors })
        .to_string()
        .replace('<', "\\u003c");
    let title = super::media::escape_html(title);
    format!(
        r#"<!DOCTYPE html>
<!--
{MERMAID_LICENCE}-->
<meta charset="utf-8">
<title>{title}</title>
<style>{STYLE}</style>
<div id="canvas" role="region" aria-roledescription="interactive diagram" tabindex="0"
     aria-label="{title} diagram — drag to pan, scroll with Command or Control to zoom">
  <div id="layer"></div>
  <div id="loading">Rendering diagram…</div>
  <div id="error" role="alert" hidden><p id="message"></p><pre id="source"></pre></div>
  <div id="hint" class="pill" aria-hidden="true" hidden>Drag to pan · Fit to overview</div>
  <div id="controls" class="pill" role="toolbar" aria-label="Diagram zoom controls" hidden>
    <button type="button" id="zoom-out" title="Zoom out (-)" aria-label="Zoom out">−</button>
    <button type="button" id="percent" title="Reset to 100% (1)">100%</button>
    <button type="button" id="zoom-in" title="Zoom in (+)" aria-label="Zoom in">+</button>
    <span class="sep" aria-hidden="true"></span>
    <button type="button" id="zoom-fit" title="Fit entire diagram (0)"
            aria-label="Fit diagram to view">Fit</button>
  </div>
</div>
<script type="application/json" id="config">{config}</script>
<script>{MERMAID}</script>
<script>{SCRIPT}</script>
"#
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(source: &str) -> String {
        diagram_page("A <b> title", source, true, &DiagramColors::default())
    }

    #[test]
    fn a_diagram_cannot_leave_its_script_or_reach_the_network() {
        let page = page("graph TD; A[\"</script><script>alert(1)</script>\"]");
        assert!(!page.contains("</script><script>alert"));
        assert!(page.contains("\\u003c/script>"));
        assert!(page.contains("A &lt;b&gt; title"));
        assert!(DIAGRAM_CSP.contains("default-src 'none'"));
        assert!(DIAGRAM_CSP.contains("connect-src 'none'"));
        assert!(!DIAGRAM_CSP.contains("http"));
    }

    #[test]
    fn mermaid_travels_inside_the_page_with_its_licence() {
        let page = page("graph TD; A-->B");
        assert!(page.contains("Knut Sveidqvist"));
        assert!(page.len() > MERMAID.len());
        assert!(!MERMAID.contains("</script"));
        assert!(!page.contains("<script src"));
    }
}
