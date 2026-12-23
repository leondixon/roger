'use strict';

const PREVIEW_PATH = /^\/api\/orchestrator\/artifacts\/[^/]+\/preview$/;

function isArtifactPreviewUrl(url, backendOrigin) {
  try {
    const parsed = new URL(url);
    return parsed.origin === backendOrigin && PREVIEW_PATH.test(parsed.pathname);
  } catch {
    return false;
  }
}

// Mockups are agent-written and could carry data out in a URL they navigate their frame to.
// The app's own page stays free to repoint its iframes, e.g. a BrowserPanel showing a preview.
function shouldBlockFrameNavigation(navigation, backendOrigin) {
  const { url, currentUrl, isMainFrame, initiatedByApp } = navigation;
  if (isMainFrame || initiatedByApp) return false;
  return (
    isArtifactPreviewUrl(currentUrl, backendOrigin) && !isArtifactPreviewUrl(url, backendOrigin)
  );
}

function attachNavigationGuard(webContents, backendOrigin) {
  webContents.on('will-frame-navigate', (event) => {
    const navigation = {
      url: event.url,
      currentUrl: event.frame?.url,
      isMainFrame: event.isMainFrame,
      initiatedByApp: Boolean(event.initiator) && !event.initiator.parent
    };
    if (shouldBlockFrameNavigation(navigation, backendOrigin)) event.preventDefault();
  });
}

module.exports = { attachNavigationGuard, shouldBlockFrameNavigation };
