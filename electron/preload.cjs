const { contextBridge, ipcRenderer } = require('electron');

contextBridge.exposeInMainWorld('rogerDesktop', {
  isElectron: true,
  getBackendUrl: () => ipcRenderer.invoke('get-backend-url'),
  getAuthToken: () => ipcRenderer.invoke('get-auth-token'),
  openExternal: (url) => ipcRenderer.invoke('open-external', url),
  pickFiles: () => ipcRenderer.invoke('pick-files'),
  pickFileRefs: () => ipcRenderer.invoke('pick-file-refs'),
  uploadPickedFile: (token) => ipcRenderer.invoke('upload-picked-file', token),
  pickDirectory: () => ipcRenderer.invoke('pick-directory'),
  copyText: (text) => ipcRenderer.invoke('copy-text', text),
  notify: (titleOrOpts, body, chatId) =>
    ipcRenderer.invoke(
      'notify',
      titleOrOpts && typeof titleOrOpts === 'object' ? titleOrOpts : { title: titleOrOpts, body, chatId }
    ),
  onNotificationOpenChat: (callback) => {
    const handler = (_event, payload) => callback(payload);
    ipcRenderer.on('notification:open-chat', handler);
    ipcRenderer.send('renderer:subscribed', 'notification:open-chat');
    return () => ipcRenderer.removeListener('notification:open-chat', handler);
  },
  getQuickEntryConfig: () => ipcRenderer.invoke('quick-entry:get-config'),
  setQuickEntryConfig: (cfg) => ipcRenderer.invoke('quick-entry:set-config', cfg),
  toggleQuickEntry: () => ipcRenderer.invoke('quick-entry:toggle'),
  submitQuickEntry: (payload) => ipcRenderer.invoke('quick-entry:submit', payload),
  closeQuickEntry: () => ipcRenderer.invoke('quick-entry:close'),
  onQuickEntrySubmit: (callback) => {
    const handler = (_event, payload) => callback(payload);
    ipcRenderer.on('quick-entry:submit', handler);
    ipcRenderer.send('renderer:subscribed', 'quick-entry:submit');
    return () => ipcRenderer.removeListener('quick-entry:submit', handler);
  },
  onQuickEntryShown: (callback) => {
    const handler = () => callback();
    ipcRenderer.on('quick-entry:shown', handler);
    return () => ipcRenderer.removeListener('quick-entry:shown', handler);
  },
  onWindowFocusChange: (callback) => {
    const handler = (_event, focused) => callback(focused);
    ipcRenderer.on('window:focus-changed', handler);
    void ipcRenderer.invoke('window:is-focused').then(callback);
    return () => ipcRenderer.removeListener('window:focus-changed', handler);
  },
  getAppVersion: () => ipcRenderer.invoke('get-app-version'),
  getDeviceInfo: () => ipcRenderer.invoke('get-device-info'),
  onNavCommand: (callback) => {
    const handler = (_event, dir) => callback(dir);
    ipcRenderer.on('nav-command', handler);
    return () => ipcRenderer.removeListener('nav-command', handler);
  },
  onMenuCommand: (callback) => {
    const handler = (_event, cmd) => callback(cmd);
    ipcRenderer.on('menu-command', handler);
    return () => ipcRenderer.removeListener('menu-command', handler);
  },
  saveAttachment: (opts) => ipcRenderer.invoke('save-attachment', opts),
  showItemInFolder: (filePath) => ipcRenderer.invoke('show-item-in-folder', filePath),
  openPath: (filePath) => ipcRenderer.invoke('open-path', filePath),
  copyImageFromUrl: (url) => ipcRenderer.invoke('copy-image-from-url', url),
  getPerfSample: () => ipcRenderer.invoke('perf:sample'),
  getDevBackendStatus: () => ipcRenderer.invoke('dev-backend:get-status'),
  reloadDevBackend: () => ipcRenderer.invoke('dev-backend:reload'),
  getDevBackendLog: () => ipcRenderer.invoke('dev-errors:get-backend-log'),
  captureDevScreenshot: (rect) => ipcRenderer.invoke('dev-errors:capture-screenshot', rect),
  onDevBackendStatus: (callback) => {
    const handler = (_event, status) => callback(status);
    ipcRenderer.on('dev-backend:status', handler);
    return () => ipcRenderer.removeListener('dev-backend:status', handler);
  },
  getAppUpdateStatus: () => ipcRenderer.invoke('app-update:get-status'),
  checkForAppUpdate: () => ipcRenderer.invoke('app-update:check'),
  downloadAppUpdate: () => ipcRenderer.invoke('app-update:download'),
  installAppUpdate: () => ipcRenderer.invoke('app-update:install'),
  onAppUpdateStatus: (callback) => {
    const handler = (_event, status) => callback(status);
    ipcRenderer.on('app-update:status', handler);
    return () => ipcRenderer.removeListener('app-update:status', handler);
  },
  platform: process.platform
});
