(function () {
  const { invoke } = window.__TAURI__.core;
  const { listen } = window.__TAURI__.event;

  const $ = (id) => document.getElementById(id);
  const listEl = $('device-list');
  const emptyEl = $('device-empty');
  const lanHintEl = $('lan-hint');
  const hostEl = $('in-host');
  const portEl = $('in-port');
  const tokenEl = $('in-token');
  const noteEl = $('save-note');
  const codeEl = $('in-code');
  const pairBtn = $('btn-pair');
  const pairNoteEl = $('pair-note');
  const targetEl = $('pair-target');
  const autostartEl = $('in-autostart');
  const autostartNoteEl = $('autostart-note');

  const PAIR_ERRORS = {
    invalid_code: 'コードが違うか期限切れです。プレイヤーの画面のコードを確認して入力し直してください。',
    unreachable: (name) => `${name} に接続できません。電源・Wi-Fi・アドレスを確認してください。`,
    unsupported: 'この AKScrobble はコードペアリングに未対応です。更新してください。',
    bad_code_format: '6桁の数字を入力してください。',
    bad_address: 'アドレスが正しくありません。',
    save_failed: 'ペアリングしましたが設定を保存できませんでした。',
  };
  let pairing = false;

  let devices = [];
  let selectedId = null; // mDNS id, or 'manual'
  let savedDevice = null;

  const isMac = /^Mac/.test(navigator.platform || '');
  let lanHintTimer = null;

  function updateLanHint() {
    if (!isMac) {
      lanHintEl.hidden = true;
      return;
    }
    if (devices.length > 0) {
      if (lanHintTimer) {
        clearTimeout(lanHintTimer);
        lanHintTimer = null;
      }
      lanHintEl.hidden = true;
      return;
    }
    if (!lanHintTimer && lanHintEl.hidden) {
      lanHintTimer = setTimeout(() => {
        lanHintTimer = null;
        if (!devices.length) lanHintEl.hidden = false;
      }, 10000);
    }
  }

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
        pairNote('');
        renderDevices();
        codeEl.focus();
      });
      listEl.appendChild(btn);
    }
    renderTarget();
  }

  // The address typed in the manual section, or null. Throws on a bad port.
  // Accepts a pasted "http://host:port/" as well as a bare host.
  function formEndpoint() {
    let host = hostEl.value.trim().replace(/^https?:\/\//i, '').replace(/\/.*$/, '');
    let port = parseInt(portEl.value, 10) || 8765;
    const withPort = host.match(/^([^:]+|\[.*\]):(\d+)$/);
    if (withPort) {
      host = withPort[1];
      port = parseInt(withPort[2], 10);
    }
    if (port < 1 || port > 65535) throw new Error('ポートは 1〜65535');
    return host ? { host, port } : null;
  }

  // The device record that the list selection / address fields point at.
  function chosenDevice() {
    const at = formEndpoint();
    if (!at) return null;
    // A selected mDNS device that is currently offline keeps its identity.
    const discovered =
      devices.find((d) => d.id === selectedId) ||
      (savedDevice && savedDevice.discovered && savedDevice.id === selectedId ? savedDevice : null);
    if (discovered && discovered.host === at.host && discovered.port === at.port) return discovered;
    return { id: 'manual', name: 'プレイヤー (手動)', host: at.host, port: at.port, discovered: false };
  }

  function renderTarget() {
    let device = null;
    try {
      device = chosenDevice();
    } catch (e) {
      /* reported on submit */
    }
    targetEl.textContent = device
      ? `接続先: ${device.name}（${device.host}:${device.port}）`
      : '上の一覧からプレイヤーを選んでください。';
    pairBtn.disabled = pairing || !device || codeEl.value.replace(/\D/g, '').length !== 6;
  }

  function pairNote(text, isError) {
    pairNoteEl.textContent = text;
    pairNoteEl.classList.toggle('is-error', !!isError);
  }

  function autostartNote(text, isError) {
    autostartNoteEl.textContent = text;
    autostartNoteEl.classList.toggle('is-error', !!isError);
  }

  async function loadAutostart() {
    autostartEl.disabled = true;
    autostartNote('');
    try {
      autostartEl.checked = await invoke('get_autostart');
      autostartEl.disabled = false;
    } catch (e) {
      console.warn(e);
      autostartNote('自動起動の状態を取得できませんでした。', true);
    }
  }

  async function load() {
    loadAutostart();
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
      codeEl.value = '';
      pairNote('');
      devices = await invoke('get_devices');
      updateLanHint();
      renderDevices();
    } catch (e) {
      console.warn(e);
    }
  }

  codeEl.addEventListener('input', () => {
    // Keep digits only, grouped 3+3 as on the player's screen.
    const digits = codeEl.value.replace(/\D/g, '').slice(0, 6);
    codeEl.value = digits.length > 3 ? `${digits.slice(0, 3)} ${digits.slice(3)}` : digits;
    renderTarget();
  });
  hostEl.addEventListener('input', renderTarget);
  portEl.addEventListener('input', renderTarget);

  $('pair-form').addEventListener('submit', async (ev) => {
    ev.preventDefault();
    // One request at a time: a second one would find the code already used.
    if (pairing) return;
    let device;
    try {
      device = chosenDevice();
    } catch (e) {
      pairNote(e.message, true);
      return;
    }
    if (!device) return;
    pairing = true;
    renderTarget();
    pairNote('ペアリング中…');
    try {
      await invoke('pair_device', { device, code: codeEl.value });
      await load(); // the manual form must not keep (and later save) the old token
      pairNote('ペアリングしました。接続します。');
    } catch (e) {
      const entry = PAIR_ERRORS[e];
      const msg = typeof entry === 'function' ? entry(device.name || 'プレイヤー') : entry;
      pairNote(msg || 'ペアリングに失敗しました。', true);
      codeEl.select();
    } finally {
      pairing = false;
      renderTarget();
    }
  });

  $('btn-save').addEventListener('click', async () => {
    let device;
    try {
      device = chosenDevice();
    } catch (e) {
      noteEl.textContent = e.message;
      return;
    }
    hostEl.value = device ? device.host : '';
    portEl.value = device ? String(device.port) : '';
    const deviceId = device ? device.id : null;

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

  autostartEl.addEventListener('change', async () => {
    const want = autostartEl.checked;
    autostartEl.disabled = true;
    autostartNote('');
    try {
      autostartEl.checked = await invoke('set_autostart', { enabled: want });
    } catch (e) {
      console.warn(e);
      autostartNote('自動起動の設定を変更できませんでした。', true);
      try {
        autostartEl.checked = await invoke('get_autostart');
      } catch (_) {
        autostartEl.checked = !want;
      }
    } finally {
      autostartEl.disabled = false;
    }
  });

  listen('akr://devices', (e) => {
    devices = e.payload || [];
    updateLanHint();
    renderDevices();
  }).catch(() => {});

  listen('akr://settings-shown', load).catch(() => {});

  load();
})();
