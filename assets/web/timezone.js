// Account time zone selector in the Account menu (or Settings in the local viewer).
// Stays hidden until /api/timezone reports an initialized profile; syncs live across the page.
(() => {
  const form = document.querySelector('#timezone-form');
  if (!form) return;
  const select = form.querySelector('#account-timezone');
  const deviceButton = form.querySelector('#timezone-device');
  const feedback = form.querySelector('#timezone-feedback');
  const t = (key, values = {}) => typeof goodmorningT === 'function' ? goodmorningT(key, values)
    : key.replace(/\{([a-z]+)\}/g, (_, name) => values[name] ?? name);
  const csrf = JSON.parse(document.querySelector('#language-config').dataset.config).csrf;

  const AREAS = ['Africa', 'America', 'Antarctica', 'Arctic', 'Asia', 'Atlantic', 'Australia', 'Europe', 'Indian', 'Pacific'];

  let initialized = false;
  let saved = null;
  let zones = [];
  let common = [];
  let zoneMap = new Map();
  let intlIndex = new Map();
  let intlKey = '';
  let listKey = '';
  let saving = false;
  let syncRevision = 0;
  let notice = '';
  let noticeIsError = false;

  function placeLabel(entry) {
    if (typeof entry.label === 'string' && entry.label) return entry.label;
    if (entry.id === 'UTC') return 'UTC';
    const slash = entry.id.indexOf('/');
    const area = slash > 0 ? entry.id.slice(0, slash) : '';
    const rest = slash > 0 && AREAS.includes(area) ? entry.id.slice(slash + 1) : entry.id;
    return rest.replaceAll('_', ' ').replaceAll('/', ' / ');
  }

  function refreshIntlIndex(entries) {
    const canonicalIds = entries.filter(entry => entry.group !== 'Current').map(entry => entry.id);
    const nextKey = canonicalIds.join(',');
    if (nextKey === intlKey) return;
    intlKey = nextKey;
    const map = new Map();
    for (const id of canonicalIds) {
      map.set(id, id);
      try {
        const normalized = new Intl.DateTimeFormat('en', {timeZone: id}).resolvedOptions().timeZone;
        if (normalized && !map.has(normalized)) map.set(normalized, id);
      } catch { /* Ignore zones unsupported by this browser's Intl. */ }
    }
    if (map.has('UTC')) map.set('Etc/UTC', 'UTC');
    intlIndex = map;
  }

  function detectDeviceZone() {
    let raw;
    try { raw = Intl.DateTimeFormat().resolvedOptions().timeZone; } catch { return null; }
    if (typeof raw !== 'string' || !raw) return null;
    if (intlIndex.has(raw)) return intlIndex.get(raw);
    try {
      const normalized = new Intl.DateTimeFormat('en', {timeZone: raw}).resolvedOptions().timeZone;
      if (normalized && intlIndex.has(normalized)) return intlIndex.get(normalized);
    } catch { /* Fall through. */ }
    return null;
  }

  function applyZoneToDocument(zone) {
    if (!zone) return;
    document.querySelectorAll('[data-zone]').forEach(node => { node.dataset.zone = zone; });
  }

  function rebuildOptions() {
    const language = typeof goodmorningLanguage === 'string' ? goodmorningLanguage : document.documentElement.lang || 'en';
    const nextKey = language + '|' + common.join(',') + '|' + zones.map(item => item.id + '=' + item.offset).join(',');
    if (nextKey === listKey) return;
    listKey = nextKey;

    const makeOption = entry => {
      const option = document.createElement('option');
      option.value = entry.id;
      const place = placeLabel(entry);
      option.textContent = entry.offset ? `${entry.offset} · ${place}` : place;
      return option;
    };

    const groups = [];
    // Legacy/alias/unresolvable zones already saved in profile.md stay selectable so users can switch cleanly.
    const legacyEntries = zones.filter(entry => entry.group === 'Current');
    if (legacyEntries.length) {
      const group = document.createElement('optgroup');
      group.label = t('Current time zone');
      group.append(...legacyEntries.map(makeOption));
      groups.push(group);
    }

    const commonEntries = common.map(id => zoneMap.get(id)).filter(Boolean)
      .sort((a, b) => a.minutes - b.minutes || a.id.localeCompare(b.id));
    if (commonEntries.length) {
      const group = document.createElement('optgroup');
      group.label = t('Common time zones');
      group.append(...commonEntries.map(makeOption));
      groups.push(group);
    }

    const byArea = new Map();
    for (const entry of zones) {
      if (!AREAS.includes(entry.group)) continue;
      if (!byArea.has(entry.group)) byArea.set(entry.group, []);
      byArea.get(entry.group).push(entry);
    }
    for (const area of AREAS) {
      const entries = byArea.get(area);
      if (!entries || !entries.length) continue;
      const group = document.createElement('optgroup');
      group.label = t(area);
      group.append(...entries.map(makeOption));
      groups.push(group);
    }

    select.replaceChildren(...groups);
  }

  function render() {
    if (!initialized || !saved || !zoneMap.has(saved)) {
      form.hidden = true;
      return;
    }
    rebuildOptions();
    select.value = saved;
    select.disabled = saving;

    const deviceZone = detectDeviceZone();
    const showDevice = Boolean(deviceZone && deviceZone !== saved);
    deviceButton.hidden = !showDevice;
    deviceButton.disabled = saving;
    if (showDevice) {
      const entry = zoneMap.get(deviceZone);
      deviceButton.textContent = t('Use this device’s time zone · {offset} {place}', {
        offset: entry.offset,
        place: placeLabel(entry),
      });
      deviceButton.dataset.deviceZone = deviceZone;
    } else {
      delete deviceButton.dataset.deviceZone;
    }

    feedback.textContent = notice ? t(notice) : saving ? t('Saving time zone…') : '';
    feedback.classList.toggle('is-error', Boolean(notice && noticeIsError));
    form.setAttribute('aria-busy', String(saving));
    form.hidden = false;
  }

  async function save(nextZone) {
    if (saving || !nextZone || nextZone === saved) return;
    syncRevision++;
    saving = true;
    notice = '';
    noticeIsError = false;
    render();
    try {
      const response = await fetch('/api/timezone', {
        method: 'POST',
        headers: {'Content-Type': 'application/json', 'X-Briefing-CSRF': csrf},
        body: JSON.stringify({timezone: nextZone}),
        credentials: 'same-origin',
        cache: 'no-store',
      });
      if (response.status === 401) { location.replace('/login'); throw new Error('Sign-in required'); }
      const result = await goodmorningJSON(response);
      if (!response.ok || typeof result.timezone !== 'string') {
        throw new Error(result.error || t('Time zone could not be saved. Try again.'));
      }
      saved = result.timezone;
      zones = zones.filter(entry => entry.group !== 'Current' || entry.id === saved);
      zoneMap = new Map(zones.map(entry => [entry.id, entry]));
      notice = 'Time zone saved.';
      noticeIsError = false;
      applyZoneToDocument(saved);
      document.dispatchEvent(new CustomEvent('secretary:timezone', {detail: {timezone: saved, source: 'picker'}}));
    } catch (error) {
      select.value = saved;
      notice = error.message || 'Time zone could not be saved. Try again.';
      noticeIsError = true;
    } finally {
      saving = false;
      render();
    }
  }

  async function sync() {
    if (saving || document.hidden) return;
    const revision = syncRevision;
    try {
      const response = await fetch('/api/timezone', {cache: 'no-store', credentials: 'same-origin'});
      if (!response.ok) return;
      const result = await goodmorningJSON(response);
      if (revision !== syncRevision || saving) return;
      if (!result.initialized || typeof result.timezone !== 'string' || !Array.isArray(result.zones)) {
        initialized = false;
        saved = null;
        render();
        return;
      }
      const previous = saved;
      initialized = true;
      saved = result.timezone;
      common = Array.isArray(result.common) ? result.common : [];
      zones = result.zones;
      zoneMap = new Map(zones.map(entry => [entry.id, entry]));
      refreshIntlIndex(zones);
      render();
      if (previous && previous !== saved) {
        applyZoneToDocument(saved);
        document.dispatchEvent(new CustomEvent('secretary:timezone', {detail: {timezone: saved, source: 'picker'}}));
      }
    } catch { /* Keep the visible state during an outage. */ }
  }

  select.addEventListener('change', () => save(select.value));
  deviceButton.addEventListener('click', () => {
    const target = deviceButton.dataset.deviceZone || detectDeviceZone();
    if (target) save(target);
  });
  form.addEventListener('submit', event => { event.preventDefault(); save(select.value); });
  document.addEventListener('website:before-refresh', event => { if (saving) event.preventDefault(); });
  document.addEventListener('website:language', render);
  document.addEventListener('secretary:timezone', event => {
    if (event.detail?.source === 'picker') return;
    if (typeof event.detail?.timezone === 'string' && event.detail.timezone) {
      applyZoneToDocument(event.detail.timezone);
    }
    if (!saving) sync();
  });
  document.addEventListener('visibilitychange', () => { if (!document.hidden) sync(); });
  window.addEventListener('focus', sync);

  sync();
})();
