(function () {
  const { invoke } = window.__TAURI__.core;
  const { listen } = window.__TAURI__.event;

  const $ = (id) => document.getElementById(id);
  const listEl = $('device-list');
  const emptyEl = $('device-empty');
  const hostEl = $('in-host');
  const portEl = $('in-port');
  const tokenEl = $('in-token');
  const noteEl = $('save-note');

  let devices = [];
  let selectedId = null; // mDNS id, or 'manual'
  let savedDevice = null;

  function renderDevices() {
    listEl.querySelectorAll('.device-item').forEach((n) => n.remove());
    emptyEl.style.display = devices.length ? 'none' : '';
    for (const d of devices) {
      const btn = document.createElement('button');
      btn.type = 'button';
      btn.className = 'device-item' + (selectedId === d.id ? ' is-selected' : '');
      btn.innerHTML = '';
      const dot = document.createElement('span');
      dot.className = 'dot';
      const name = document.createElement('span');
      name.className = 'name';
      name.textContent = d.name;
      const addr = document.createElement('span');
      addr.className = 'addr';
      addr.textContent = `${d.host}:${d.port}`;
      btn.append(dot, name, addr);
      btn.addEventListener('click', () => {
        selectedId = d.id;
        hostEl.value = d.host;
        portEl.value = String(d.port);
        renderDevices();
      });
      listEl.appendChild(btn);
    }
  }

  async function load() {
    try {
      const cfg = await invoke('get_config');
      tokenEl.value = cfg.token || '';
      selectedId = cfg.deviceId || null;
      savedDevice = cfg.device || null;
      hostEl.value = '';
      portEl.value = '';
      if (cfg.device) {
        hostEl.value = cfg.device.host || '';
        portEl.value = cfg.device.port ? String(cfg.device.port) : '';
      }
      devices = await invoke('get_devices');
      renderDevices();
    } catch (e) {
      console.warn(e);
    }
  }

  $('btn-save').addEventListener('click', async () => {
    // Accept a pasted "http://host:port/" as well as a bare host.
    let host = hostEl.value.trim().replace(/^https?:\/\//i, '').replace(/\/.*$/, '');
    let port = parseInt(portEl.value, 10) || 8765;
    const withPort = host.match(/^([^:]+|\[.*\]):(\d+)$/);
    if (withPort) {
      host = withPort[1];
      port = parseInt(withPort[2], 10);
    }
    if (port < 1 || port > 65535) {
      noteEl.textContent = 'ポートは 1〜65535';
      return;
    }
    hostEl.value = host;
    portEl.value = host ? String(port) : '';
    let device = null;
    let deviceId = null;

    // A selected mDNS device that is currently offline keeps its identity.
    const discovered =
      devices.find((d) => d.id === selectedId) ||
      (savedDevice && savedDevice.discovered && savedDevice.id === selectedId ? savedDevice : null);
    if (discovered && discovered.host === host && discovered.port === port) {
      device = discovered;
      deviceId = discovered.id;
    } else if (host) {
      device = { id: 'manual', name: 'SP3000 (手動)', host, port, discovered: false };
      deviceId = 'manual';
    }

    const config = { token: tokenEl.value.trim(), deviceId, device };
    try {
      await invoke('save_config', { config });
      savedDevice = device;
      selectedId = deviceId;
      renderDevices();
      noteEl.textContent = '保存しました';
      setTimeout(() => (noteEl.textContent = ''), 2500);
    } catch (e) {
      noteEl.textContent = `保存に失敗: ${e}`;
    }
  });

  $('btn-close').addEventListener('click', () => {
    invoke('hide_current_window').catch(() => {});
  });

  listen('akr://devices', (e) => {
    devices = e.payload || [];
    renderDevices();
  }).catch(() => {});

  listen('akr://settings-shown', load).catch(() => {});

  load();
})();
