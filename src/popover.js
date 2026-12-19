(function () {
  const { invoke } = window.__TAURI__.core;
  const { listen, emit } = window.__TAURI__.event;
  const windowLabel = window.__TAURI__.window.getCurrentWindow().label;
  if (windowLabel !== 'popover') {
    document.body.classList.add('windowed');
  }

  const $ = (id) => document.getElementById(id);
  const els = {
    viewConnected: $('view-connected'),
    viewDisconnected: $('view-disconnected'),
    hdrDevice: $('hdr-device'),
    battery: $('battery'),
    batteryFill: $('battery-fill'),
    batteryText: $('battery-text'),
    artImg: $('art-img'),
    artGlyph: $('art-glyph'),
    darPill: $('dar-pill'),
    formatSpec: $('format-spec'),
    title: $('track-title'),
    marqueeViewport: $('marquee-viewport'),
    marqueeTrack: $('marquee-track'),
    marqueeItems: [$('marquee-item-1'), $('marquee-item-2')],
    seekSlider: $('seek-slider'),
    seekFill: $('seek-fill'),
    timeElapsed: $('time-elapsed'),
    timeTotal: $('time-total'),
    btnPlay: $('btn-play'),
    iconPlay: $('icon-play'),
    iconPause: $('icon-pause'),
    btnRepeat: $('btn-repeat'),
    btnShuffle: $('btn-shuffle'),
    volSlider: $('volume-slider'),
    volFill: $('volume-fill'),
    volReadout: $('volume-readout'),
    playerName: document.querySelector('#view-connected .player-name span'),
    disconnectedStatus: $('disconnected-status'),
    disconnectedTitle: $('disconnected-title'),
    disconnectedDesc: $('disconnected-desc'),
    updateBanner: $('update-banner'),
    updateBannerText: $('update-banner-text'),
    btnInstallUpdate: $('btn-install-update'),
  };

  /* ------------------------------ state ------------------------------ */
  let currentSnap = null;
  let status = null;          // last /api/status JSON
  let basePosMs = 0;          // position at last status
  let baseAtMs = 0;           // performance.now() at last status
  let speed = 0;              // playback speed while playing
  let durationMs = 0;
  let playing = false;
  let seekDragging = false;
  let seekPreviewMs = 0;
  let volDragging = false;
  let lastMarqueeKey = '';
  let lastArtUrl = null;
  // Shuffle/repeat cannot be read back from AKMusic (design §5). null = unknown;
  // after a click it is only our guess, and is labelled as such.
  const optimistic = { shuffle: null, repeat: null };
  let toggleDevice = null;
  let errorTimer = 0;

  function isPlayingState(st) {
    if (!st) return false;
    if (typeof st.state === 'string') return st.state.toLowerCase() === 'playing';
    if (typeof st.state === 'number') return st.state === 3; // PlaybackState.PLAYING
    return false;
  }

  function fmtTime(ms) {
    if (!isFinite(ms) || ms < 0) ms = 0;
    const s = Math.floor(ms / 1000);
    return `${Math.floor(s / 60)}:${String(s % 60).padStart(2, '0')}`;
  }

  function fmtRate(hz) {
    if (!hz) return '';
    const khz = hz / 1000;
    return `${Number.isInteger(khz) ? khz : khz.toFixed(1)}kHz`;
  }

  /* Compose the format line exactly like AKMusic's own display:
     DAR on (DSD):  "6.1MHz / FLAC"                (pill shown)
     DAR on (PCM):  "384kHz / FLAC" or "352.8kHz / FLAC" for 44.1k sources
     DAR off:       "24bit / 96kHz / FLAC"         (source spec, no pill) */
  function formatLine(st) {
    const f = st.format || {};
    const codec = f.codec || f.mime || '';
    const join = (parts) => parts.filter(Boolean).join(' / ');
    const dar = st.dar || {};
    if (dar.enabled) {
      const pcm = f.sampleRate && f.sampleRate % 11025 === 0 ? '352.8kHz' : '384kHz';
      return { pill: true, text: join([dar.option === 1 ? '6.1MHz' : pcm, codec]) };
    }
    const bits = f.bitDepth ? `${f.bitDepth}bit` : '';
    return { pill: false, text: join([bits, fmtRate(f.sampleRate), codec]) || '—' };
  }

  function currentPosMs() {
    if (seekDragging) return seekPreviewMs;
    if (!playing) return basePosMs;
    const p = basePosMs + (performance.now() - baseAtMs) * (speed || 1);
    return durationMs > 0 ? Math.min(p, durationMs) : p;
  }

  function paintSeek() {
    const pos = currentPosMs();
    const ratio = durationMs > 0 ? Math.max(0, Math.min(1, pos / durationMs)) : 0;
    els.seekFill.style.width = `${(ratio * 100).toFixed(1)}%`;
    els.seekSlider.setAttribute('aria-valuemax', String(Math.round(durationMs / 1000)));
    els.seekSlider.setAttribute('aria-valuenow', String(Math.round(pos / 1000)));
    els.timeElapsed.textContent = fmtTime(pos);
    els.timeTotal.textContent = fmtTime(durationMs);
  }

  function paintVolume(v) {
    const max = volumeMaxOf(status);
    const val = Math.max(0, Math.min(max, Math.round(v || 0)));
    els.volFill.style.width = `${((val / max) * 100).toFixed(1)}%`;
    els.volSlider.setAttribute('aria-valuemax', String(max));
    els.volSlider.setAttribute('aria-valuenow', String(val));
    els.volReadout.innerHTML = `${val}<span class="volume-scale">/${max}</span>`;
  }

  function paintToggle(btn, label, key) {
    // AKMusic does not expose this state, so even a server-sent value is only
    // an initial guess and is never presented as confirmed.
    if (optimistic[key] === null && status && typeof status[key] === 'boolean') {
      optimistic[key] = status[key];
    }
    const value = optimistic[key];
    btn.classList.toggle('is-active', value === true);
    btn.setAttribute('aria-pressed', value === null ? 'mixed' : String(value));
    const text = value === null ? '切替（状態は取得できません）' : `：${value ? 'オン' : 'オフ'}`;
    btn.title = `${label}${text}${value !== null ? '（推定）' : ''}`;
  }

  function paintToggles() {
    paintToggle(els.btnShuffle, 'シャッフル', 'shuffle');
    paintToggle(els.btnRepeat, 'リピート', 'repeat');
  }

  function paintMarquee(st) {
    const artist = st.artist || '';
    const album = st.album || '';
    const key = `${artist}|${album}`;
    if (key === lastMarqueeKey) return;
    lastMarqueeKey = key;
    const html = album
      ? `${escapeHtml(artist)} <span class="album-inline">/ ${escapeHtml(album)}</span>`
      : escapeHtml(artist);
    els.marqueeItems.forEach((el) => { el.innerHTML = html; });
    els.marqueeViewport.setAttribute('aria-label', `アーティスト：${artist}${album ? ` / アルバム：${album}` : ''}`);
    // Only scroll when the line actually overflows.
    els.marqueeTrack.classList.remove('no-scroll');
    requestAnimationFrame(() => {
      const item = els.marqueeItems[0];
      const textWidth = item.offsetWidth - parseFloat(getComputedStyle(item).paddingRight);
      const fits = textWidth <= els.marqueeViewport.offsetWidth * 0.9; // edge fade
      els.marqueeTrack.classList.toggle('no-scroll', fits);
    });
  }

  function escapeHtml(s) {
    const d = document.createElement('div');
    d.textContent = s;
    return d.innerHTML;
  }

  function paintBattery(st) {
    const b = st.battery;
    let level = null;
    let charging = false;
    if (typeof b === 'number') level = b;
    else if (b && typeof b === 'object') {
      level = typeof b.level === 'number' ? b.level : null;
      charging = !!b.charging;
    }
    if (level === null || level < 0) {
      els.battery.style.visibility = 'hidden';
      return;
    }
    els.battery.style.visibility = '';
    els.batteryText.textContent = `${Math.round(level)}%${charging ? ' ⚡' : ''}`;
    const w = 13.2 * Math.max(0, Math.min(100, level)) / 100;
    els.batteryFill.setAttribute('width', w.toFixed(1));
  }

  function render(snap) {
    currentSnap = snap;
    const name = (snap && snap.deviceName) || 'プレイヤー';
    const connected = !!(snap && snap.connected && snap.status);
    els.viewConnected.hidden = !connected;
    els.viewDisconnected.hidden = connected;
    if (!connected) {
      // Drop everything learned from the dead session.
      status = null;
      optimistic.shuffle = optimistic.repeat = null;
      els.disconnectedStatus.textContent = `${name} 未接続`;
      els.disconnectedTitle.textContent = `${name}が見つかりません`;
      els.disconnectedDesc.textContent = snap && snap.error === 'unauthorized'
        ? 'ペアリングが無効です。設定からもう一度ペアリングしてください。'
        : `同じホームネットワーク上に接続されていることを確認してください。設定から${name}を選び、6桁のコードでペアリングします。`;
      return;
    }
    if (snap.deviceName !== toggleDevice) {
      toggleDevice = snap.deviceName;
      optimistic.shuffle = optimistic.repeat = null;
    }

    const st = snap.status;
    status = st;
    playing = isPlayingState(st);
    durationMs = st.durationMs || 0;
    basePosMs = st.positionMs || 0;
    // Age the position by however long ago it was first reported.
    baseAtMs = performance.now() - Math.max(0, Date.now() - (snap.receivedAtMs || Date.now()));
    speed = typeof st.speed === 'number' ? st.speed : playing ? 1 : 0;

    els.hdrDevice.textContent = `${name} 接続中`;
    els.title.textContent = st.title || '—';
    paintMarquee(st);
    paintBattery(st);

    const fl = formatLine(st);
    els.darPill.style.display = fl.pill ? '' : 'none';
    els.formatSpec.textContent = fl.text;

    els.iconPause.style.display = playing ? '' : 'none';
    els.iconPlay.style.display = playing ? 'none' : '';
    els.btnPlay.setAttribute('aria-pressed', String(playing));
    els.btnPlay.title = playing ? '一時停止' : '再生';

    if (snap.artDataUrl !== lastArtUrl) {
      lastArtUrl = snap.artDataUrl;
      if (lastArtUrl) {
        els.artImg.src = lastArtUrl;
        els.artImg.hidden = false;
        els.artGlyph.style.display = 'none';
      } else {
        els.artImg.hidden = true;
        els.artGlyph.style.display = '';
      }
    }

    const volume = volumeOf(st);
    if (!volDragging && volume !== null) paintVolume(volume);
    paintToggles();
    paintSeek();
  }

  // docs/api.md: number + volumeMax. { current, max } (the first server
  // build) is still accepted, as it costs next to nothing.
  function volumeMaxOf(st) {
    const max = (st && st.volumeMax) || (st && st.volume && st.volume.max);
    return typeof max === 'number' && max > 0 ? max : 150;
  }

  function volumeOf(st) {
    const v = st && st.volume;
    if (typeof v === 'number') return v;
    return v && typeof v.current === 'number' ? v.current : null;
  }

  /* ---------------------------- controls ----------------------------- */
  function showError(code) {
    const name = (currentSnap && currentSnap.deviceName) || 'プレイヤー';
    const message = {
      not_connected: '未接続です',
      player_unavailable: 'プレイヤー未接続',
      write_settings_not_granted: `DAR: ${name} 側の設定変更許可が必要`,
      write_settings_rejected: `DAR: ${name} が変更を拒否`,
      volume_not_permitted: '音量変更が許可されていません',
      audio_unavailable: '音量を操作できません',
    }[code] || '操作に失敗しました';
    els.playerName.textContent = message;
    clearTimeout(errorTimer);
    errorTimer = setTimeout(() => (els.playerName.textContent = 'AKMusic'), 4000);
  }

  function control(action, extra) {
    return invoke('control', { action, extra: extra || null }).then(
      () => true,
      (e) => {
        console.warn(`[akremote] control ${action} failed:`, e);
        showError(String(e));
        return false;
      }
    );
  }

  els.btnPlay.addEventListener('click', () => control('toggle'));
  $('btn-next').addEventListener('click', () => control('next'));
  $('btn-prev').addEventListener('click', () => control('prev'));

  // Send-only toggles: flip the guess, and take it back if the send fails.
  function sendToggle(key) {
    const previous = optimistic[key];
    optimistic[key] = !previous;
    paintToggles();
    emit('akr://toggle-guess', { key, value: optimistic[key], device: toggleDevice }).catch(() => {});
    control(key).then((ok) => {
      if (!ok) {
        optimistic[key] = previous;
        paintToggles();
        emit('akr://toggle-guess', { key, value: optimistic[key], device: toggleDevice }).catch(() => {});
      }
    });
  }
  els.btnShuffle.addEventListener('click', () => sendToggle('shuffle'));
  els.btnRepeat.addEventListener('click', () => sendToggle('repeat'));

  listen('akr://toggle-guess', (e) => {
    const p = e && e.payload;
    if (!p || p.device !== toggleDevice) return;
    if (p.key !== 'shuffle' && p.key !== 'repeat') return;
    optimistic[p.key] = p.value;
    paintToggles();
  }).catch((e) => console.warn(e));

  const openSettings = () => invoke('open_settings').catch(() => {});
  $('btn-settings').addEventListener('click', openSettings);
  $('btn-settings-2').addEventListener('click', openSettings);
  $('btn-retry').addEventListener('click', () => {
    invoke('reconnect').catch(() => {});
  });

  document.addEventListener('keydown', (e) => {
    if (e.key === 'Escape' && windowLabel === 'popover') {
      invoke('hide_popover').catch(() => {});
    }
  });

  /* ------------------------- slider dragging ------------------------- */
  function sliderRatio(el, clientX) {
    const rect = el.getBoundingClientRect();
    return Math.max(0, Math.min(1, (clientX - rect.left) / rect.width));
  }

  function bindDrag(el, { canStart, onMove, onCommit, onCancel }) {
    let active = false;
    el.addEventListener('pointerdown', (e) => {
      if (e.button !== 0 || !canStart()) return;
      active = true;
      el.setPointerCapture(e.pointerId);
      onMove(sliderRatio(el, e.clientX));
    });
    el.addEventListener('pointermove', (e) => {
      if (active) onMove(sliderRatio(el, e.clientX));
    });
    el.addEventListener('pointerup', (e) => {
      if (!active) return;
      active = false;
      onCommit(sliderRatio(el, e.clientX));
    });
    // A cancelled gesture must never send anything (volume accidents).
    el.addEventListener('pointercancel', () => {
      if (!active) return;
      active = false;
      onCancel();
    });
  }

  bindDrag(els.seekSlider, {
    canStart: () => durationMs > 0,
    onMove: (r) => {
      seekDragging = true;
      seekPreviewMs = r * durationMs;
      paintSeek();
    },
    onCommit: (r) => {
      const target = Math.round(r * durationMs);
      seekDragging = false;
      basePosMs = target;
      baseAtMs = performance.now();
      paintSeek();
      control('seek', { value: target });
    },
    onCancel: () => {
      seekDragging = false;
      paintSeek();
    },
  });

  bindDrag(els.volSlider, {
    canStart: () => volumeOf(status) !== null,
    onMove: (r) => {
      volDragging = true;
      paintVolume(r * volumeMaxOf(status));
    },
    onCommit: (r) => {
      volDragging = false;
      const v = Math.round(r * volumeMaxOf(status));
      paintVolume(v);
      control('setVolume', { value: v });
    },
    onCancel: () => {
      volDragging = false;
      paintVolume(volumeOf(status));
    },
  });

  /* ------------------------------ loop ------------------------------- */
  (function tick() {
    if (status && !els.viewConnected.hidden) paintSeek();
    requestAnimationFrame(tick);
  })();

  /* ---------------------------- updates ------------------------------ */
  function renderUpdate(state) {
    const phase = state && state.phase;
    const version = state && state.version;
    const show =
      !!version &&
      (phase === 'available' || phase === 'installing' || phase === 'error');
    els.updateBanner.hidden = !show;
    if (!show) return;
    els.updateBannerText.textContent = `v${version} が利用可能`;
    const installing = phase === 'installing';
    els.btnInstallUpdate.disabled = installing;
    els.btnInstallUpdate.textContent = installing ? 'インストール中…' : 'インストール';
  }

  els.btnInstallUpdate.addEventListener('click', () => {
    invoke('install_update').catch((e) => console.warn('[akremote] install_update:', e));
  });

  // Subscribe first, then read the current state, so no update falls between.
  let pushed = false;
  listen('akr://status', (e) => {
    pushed = true;
    render(e.payload);
  })
    .then(() => invoke('get_snapshot'))
    .then((snap) => {
      if (!pushed) render(snap);
    })
    .catch((e) => console.warn(e));

  let updatePushed = false;
  listen('akr://update', (e) => {
    updatePushed = true;
    renderUpdate(e.payload);
  })
    .then(() => invoke('get_update_state'))
    .then((state) => {
      if (!updatePushed) renderUpdate(state);
    })
    .catch((e) => console.warn(e));
})();
