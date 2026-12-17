const { contextBridge, ipcRenderer } = require('electron');

contextBridge.exposeInMainWorld('uniview', {
  platform: process.platform,
  getConfig: () => ipcRenderer.invoke('config:get'),
  inputAvailable: () => ipcRenderer.invoke('input:available'),
  sendInput: (ev) => ipcRenderer.send('input:event', ev),
  releaseAll: () => ipcRenderer.send('input:release-all'),
});
