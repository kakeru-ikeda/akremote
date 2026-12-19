(function () {
  const { invoke } = window.__TAURI__.core;
  const { listen } = window.__TAURI__.event;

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
    darBtns: { off: $('dar-off'), pcm: $('dar-pcm'), dsd: $('dar-dsd') },
    darNote: $('dar-note'),
  };

  /* ------------------------------ state ------------------------------ */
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
  // Shuffle/repeat cannot be read back from AKMusic (design §5): optimistic.
  const optimistic = { shuffle: false, repeat: false };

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
     DAR on (DSD):  "6.1MHz / FLAC"   (pill shown)
     DAR on (PCM):  "384kHz / FLAC"   (pill shown)
     DAR off:       "24bit / 96kHz / FLAC" (source spec, no pill) */
  function formatLine(st) {
    const f = st.format || {};
    const codec = f.codec || f.mime || '';
    const dar = st.dar || {};
    if (dar.enabled) {
      return { pill: true, text: dar.option === 1 ? `6.1MHz / ${codec}` : `384kHz / ${codec}` };
    }
    const parts = [];
    if (f.bitDepth) parts.push(`${f.bitDepth}bit`);
    if (f.sampleRate) parts.push(fmtRate(f.sampleRate));
    if (codec) parts.push(codec);
    return { pill: false, text: parts.join(' / ') || '—' };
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
    const val = Math.max(0, Math.min(150, Math.round(v || 0)));
    els.volFill.style.width = `${((val / 150) * 100).toFixed(1)}%`;
    els.volSlider.setAttribute('aria-valuenow', String(val));
    els.volReadout.innerHTML = `${val}<span class="volume-scale">/150</span>`;
  }

  function paintDar(st) {
    const dar = (st && st.dar) || {};
    const mode = !dar.enabled ? 'off' : dar.option === 1 ? 'dsd' : 'pcm';
    for (const [k, btn] of Object.entries(els.darBtns)) {
      btn.classList.toggle('is-active', k === mode);
    }
    els.darNote.textContent =
      mode === 'off' ? 'アップサンプリング' : mode === 'pcm' ? '最大 384kHz へ変換' : 'DSD へ変換';
  }

  function paintToggles() {
    els.btnShuffle.classList.toggle('is-active', optimistic.shuffle);
    els.btnShuffle.setAttribute('aria-pressed', String(optimistic.shuffle));
    els.btnShuffle.title = `シャッフル：${optimistic.shuffle ? 'オン' : 'オフ'}`;
    els.btnRepeat.classList.toggle('is-active', optimistic.repeat);
    els.btnRepeat.setAttribute('aria-pressed', String(optimistic.repeat));
    els.btnRepeat.title = `リピート：${optimistic.repeat ? 'オン' : 'オフ'}`;
    if (status && typeof status.shuffle === 'boolean' && !optimistic.touched) {
      optimistic.shuffle = status.shuffle;
    }
    if (status && typeof status.repeat === 'boolean' && !optimistic.touched) {
      optimistic.repeat = status.repeat;
    }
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
    requestAnimationFrame(() => {
      const item = els.marqueeItems[0];
      const fits = item.offsetWidth <= els.marqueeViewport.offsetWidth + 4;
      els.marqueeTrack.classList.toggle('no-scroll', fits);
      els.marqueeItems[1].style.visibility = fits ? 'hidden' : '';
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
    if (level === null) {
      els.battery.style.visibility = 'hidden';
      return;
    }
    els.battery.style.visibility = '';
    els.batteryText.textContent = `${Math.round(level)}%${charging ? ' ⚡' : ''}`;
    const w = 13.2 * Math.max(0, Math.min(100, level)) / 100;
    els.batteryFill.setAttribute('width', w.toFixed(1));
  }

  function render(snap) {
    const connected = !!(snap && snap.connected && snap.status);
    els.viewConnected.hidden = !connected;
    els.viewDisconnected.hidden = connected;
    if (!connected) return;

    const st = snap.status;
    status = st;
    playing = isPlayingState(st);
    durationMs = st.durationMs || 0;
    basePosMs = st.positionMs || 0;
    baseAtMs = performance.now();
    speed = typeof st.speed === 'number' ? st.speed : playing ? 1 : 0;

    els.hdrDevice.textContent = `${snap.deviceName || 'SP3000'} 接続中`;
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

    if (!volDragging && typeof st.volume === 'number') paintVolume(st.volume);
    paintDar(st);
    paintToggles();
    paintSeek();
  }

  /* ---------------------------- controls ----------------------------- */
  function control(action, extra) {
    invoke('control', { action, extra: extra || null }).catch((e) =>
      console.warn(`[akremote] control ${action} failed:`, e)
    );
  }

  els.btnPlay.addEventListener('click', () => control('toggle'));
  $('btn-next').addEventListener('click', () => control('next'));
  $('btn-prev').addEventListener('click', () => control('prev'));

  els.btnShuffle.addEventListener('click', () => {
    optimistic.shuffle = !optimistic.shuffle;
    optimistic.touched = true;
    paintToggles();
    control('shuffle');
  });
  els.btnRepeat.addEventListener('click', () => {
    optimistic.repeat = !optimistic.repeat;
    optimistic.touched = true;
    paintToggles();
    control('repeat');
  });

  for (const [mode, btn] of Object.entries(els.darBtns)) {
    btn.addEventListener('click', () => {
      const extra =
        mode === 'off'
          ? { darEnabled: false }
          : mode === 'pcm'
            ? { darEnabled: true, darOption: 0 }
            : { darEnabled: true, darOption: 1 };
      control('setDar', extra);
      // Optimistic repaint; the next SSE status confirms it.
      if (status) {
        status.dar = { enabled: extra.darEnabled, option: extra.darOption || 0 };
        paintDar(status);
        const fl = formatLine(status);
        els.darPill.style.display = fl.pill ? '' : 'none';
        els.formatSpec.textContent = fl.text;
      }
    });
  }

  const openSettings = () => invoke('open_settings').catch(() => {});
  $('btn-settings').addEventListener('click', openSettings);
  $('btn-settings-2').addEventListener('click', openSettings);
  $('btn-retry').addEventListener('click', () => {
    invoke('get_snapshot').then(render).catch(() => {});
  });

  document.addEventListener('keydown', (e) => {
    if (e.key === 'Escape') invoke('hide_popover').catch(() => {});
  });

  /* ------------------------- slider dragging ------------------------- */
  function sliderRatio(el, clientX) {
    const rect = el.getBoundingClientRect();
    return Math.max(0, Math.min(1, (clientX - rect.left) / rect.width));
  }

  function bindDrag(el, { onMove, onCommit }) {
    let active = false;
    el.addEventListener('pointerdown', (e) => {
      active = true;
      el.setPointerCapture(e.pointerId);
      onMove(sliderRatio(el, e.clientX));
    });
    el.addEventListener('pointermove', (e) => {
      if (active) onMove(sliderRatio(el, e.clientX));
    });
    const end = (e) => {
      if (!active) return;
      active = false;
      onCommit(sliderRatio(el, e.clientX));
    };
    el.addEventListener('pointerup', end);
    el.addEventListener('pointercancel', end);
  }

  bindDrag(els.seekSlider, {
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
  });

  bindDrag(els.volSlider, {
    onMove: (r) => {
      volDragging = true;
      paintVolume(r * 150);
    },
    onCommit: (r) => {
      volDragging = false;
      const v = Math.round(r * 150);
      paintVolume(v);
      control('setVolume', { value: v });
    },
  });

  /* ------------------------------ loop ------------------------------- */
  (function tick() {
    if (status && !els.viewConnected.hidden) paintSeek();
    requestAnimationFrame(tick);
  })();

  invoke('get_snapshot').then(render).catch((e) => console.warn(e));
  listen('akr://status', (e) => render(e.payload)).catch((e) => console.warn(e));
})();
