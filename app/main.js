const { app, BrowserWindow, ipcMain, desktopCapturer, screen, session, net } = require('electron');
const path = require('path');
const fs = require('fs');
const input = require('./input');

let win;

function primaryScreenSource(sources) {
  const primaryId = String(screen.getPrimaryDisplay().id);
  return sources.find((s) => s.display_id === primaryId) || sources[0];
}

function readLocalConfig() {
  try {
    const text = fs.readFileSync(path.join(__dirname, 'config.json'), 'utf8').replace(/^﻿/, '');
    return JSON.parse(text);
  } catch {
    return {};
  }
}

// Nếu config.json có "serverListUrl" (vd. file server.json trên GitHub), lấy địa chỉ máy chủ mới nhất từ đó.
// Nhờ vậy khi địa chỉ Cloudflare Tunnel đổi, các bản app đã phát hành không cần build lại.
async function loadConfig() {
  const cfg = readLocalConfig();
  if (!cfg.serverListUrl) return cfg;
  try {
    const url = cfg.serverListUrl + (cfg.serverListUrl.includes('?') ? '&' : '?') + 't=' + Date.now();
    const res = await net.fetch(url, { signal: AbortSignal.timeout(6000), cache: 'no-store' });
    if (res.ok) {
      const remote = JSON.parse((await res.text()).replace(/^﻿/, ''));
      if (typeof remote.server === 'string' && /^wss?:\/\//.test(remote.server)) cfg.server = remote.server;
    }
  } catch (err) {
    console.warn('[config] không tải được serverListUrl:', err.message);
  }
  return cfg;
}

function createWindow() {
  win = new BrowserWindow({
    width: 1100,
    height: 720,
    minWidth: 760,
    minHeight: 520,
    title: 'Uniview',
    backgroundColor: '#0f1115',
    autoHideMenuBar: true,
    webPreferences: {
      preload: path.join(__dirname, 'preload.js'),
      contextIsolation: true,
      nodeIntegration: false,
      sandbox: true,
      backgroundThrottling: false,
    },
  });
  win.loadFile(path.join(__dirname, 'renderer', 'index.html'));
}

app.whenReady().then(() => {
  // getDisplayMedia() trong renderer -> tự chọn màn hình chính, không hiện hộp thoại chọn
  session.defaultSession.setDisplayMediaRequestHandler(async (_req, callback) => {
    try {
      const sources = await desktopCapturer.getSources({ types: ['screen'] });
      callback({ video: primaryScreenSource(sources) });
    } catch (err) {
      console.error('desktopCapturer failed', err);
      callback({});
    }
  });

  ipcMain.handle('input:available', () => input.available());
  ipcMain.handle('config:get', () => loadConfig());
  ipcMain.on('input:event', (_e, ev) => input.handle(ev));
  ipcMain.on('input:release-all', () => input.releaseAll());

  createWindow();
  app.on('activate', () => {
    if (BrowserWindow.getAllWindows().length === 0) createWindow();
  });
});

app.on('window-all-closed', () => {
  input.releaseAll();
  if (process.platform !== 'darwin') app.quit();
});
