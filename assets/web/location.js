// Account location selector in the Account menu (or Settings in the local viewer).
// Stays hidden until /api/location confirms an initialized profile; syncs live across the page.
(() => {
  const form = document.querySelector('#location-form');
  if (!form) return;
  const currentLine = form.querySelector('#location-current');
  const input = form.querySelector('#account-location');
  const searchButton = form.querySelector('#location-search');
  const resultsList = form.querySelector('#location-results');
  const feedback = form.querySelector('#location-feedback');
  const t = (key, values = {}) => typeof goodmorningT === 'function' ? goodmorningT(key, values)
    : key.replace(/\{([a-z]+)\}/g, (_, name) => values[name] ?? name);
  const csrf = JSON.parse(document.querySelector('#language-config').dataset.config).csrf;

  let initialized = false;
  let saved = null;
  let candidates = [];
  let searching = false;
  let saving = false;
  let syncRevision = 0;
  let searchRevision = 0;
  let debounceTimer = null;
  let notice = '';
  let noticeIsError = false;
  let noMatches = false;

  function shortCity(city) {
    if (typeof city !== 'string') return '';
    return city.split(',', 1)[0].trim();
  }

  function formatCurrent(loc) {
    if (!loc) return '';
    const parts = [];
    const name = shortCity(loc.city);
    if (name) parts.push(name);
    const zone = loc.offset || loc.timezone;
    if (zone) parts.push(zone);
    return parts.join(' · ');
  }

  function applyZoneToDocument(zone) {
    if (!zone) return;
    document.querySelectorAll('[data-zone]').forEach(node => { node.dataset.zone = zone; });
  }

  function renderResults() {
    if (!candidates.length) {
      resultsList.replaceChildren();
      resultsList.hidden = true;
      return;
    }
    resultsList.replaceChildren(...candidates.map(entry => {
      const li = document.createElement('li');
      const button = document.createElement('button');
      button.type = 'button';
      button.className = 'location-option';
      button.setAttribute('role', 'option');
      button.disabled = saving;
      const name = document.createElement('span');
      name.className = 'location-option-name';
      name.textContent = entry.label || entry.city;
      const meta = document.createElement('span');
      meta.className = 'location-option-meta';
      meta.textContent = entry.offset || entry.timezone || '';
      button.append(name, meta);
      button.addEventListener('click', () => save(entry));
      li.append(button);
      return li;
    }));
    resultsList.hidden = false;
  }

  function render() {
    if (!initialized || !saved) {
      form.hidden = true;
      return;
    }
    currentLine.textContent = formatCurrent(saved);
    currentLine.hidden = !currentLine.textContent;
    input.placeholder = t('Search city, e.g. London or Tokyo');
    input.disabled = saving;
    searchButton.disabled = saving || searching;
    searchButton.textContent = t(searching ? 'Searching…' : 'Search');
    renderResults();

    const status = notice ? t(notice)
      : saving ? t('Saving location…')
      : searching ? t('Searching…')
      : noMatches ? t('No matching places found. Try adding the country.')
      : '';
    feedback.textContent = status;
    feedback.classList.toggle('is-error', Boolean(notice && noticeIsError));
    form.setAttribute('aria-busy', String(saving || searching));
    form.hidden = false;
  }

  async function search(rawQuery) {
    clearTimeout(debounceTimer);
    const query = (rawQuery ?? input.value).trim();
    if (!query) {
      searchRevision++;
      candidates = [];
      searching = false;
      noMatches = false;
      notice = '';
      noticeIsError = false;
      render();
      return;
    }
    const revision = ++searchRevision;
    searching = true;
    noMatches = false;
    notice = '';
    noticeIsError = false;
    render();
    try {
      const response = await fetch('/api/location/search?q=' + encodeURIComponent(query), {
        cache: 'no-store',
        credentials: 'same-origin',
      });
      if (revision !== searchRevision) return;
      if (response.status === 401) { location.replace('/login'); throw new Error('Sign-in required'); }
      const result = await goodmorningJSON(response);
      if (revision !== searchRevision) return;
      if (!response.ok || !Array.isArray(result.results)) {
        throw new Error(result.error || 'Location search is temporarily unavailable. Try again.');
      }
      candidates = result.results;
      noMatches = candidates.length === 0;
    } catch (error) {
      if (revision !== searchRevision) return;
      candidates = [];
      noMatches = false;
      notice = error.message || 'Location search is temporarily unavailable. Try again.';
      noticeIsError = true;
    } finally {
      if (revision === searchRevision) {
        searching = false;
        render();
      }
    }
  }

  async function save(entry) {
    if (saving || !entry || !entry.city || !entry.timezone) return;
    clearTimeout(debounceTimer);
    searchRevision++;
    syncRevision++;
    saving = true;
    searching = false;
    noMatches = false;
    notice = '';
    noticeIsError = false;
    render();
    try {
      const payload = {
        city: entry.city,
        region: entry.region,
        timezone: entry.timezone,
      };
      if (entry.country_code) payload.country_code = entry.country_code;
      if (typeof entry.latitude === 'number' && typeof entry.longitude === 'number') {
        payload.latitude = entry.latitude;
        payload.longitude = entry.longitude;
      }
      if (entry.name) payload.name = entry.name;
      if (entry.admin1) payload.admin1 = entry.admin1;

      const response = await fetch('/api/location', {
        method: 'POST',
        headers: {'Content-Type': 'application/json', 'X-Briefing-CSRF': csrf},
        body: JSON.stringify(payload),
        credentials: 'same-origin',
        cache: 'no-store',
      });
      if (response.status === 401) { location.replace('/login'); throw new Error('Sign-in required'); }
      const result = await goodmorningJSON(response);
      if (!response.ok || typeof result.timezone !== 'string' || typeof result.city !== 'string') {
        throw new Error(result.error || 'Location could not be saved. Try again.');
      }
      saved = {
        city: result.city,
        region: result.region,
        timezone: result.timezone,
        offset: result.offset || '',
      };
      candidates = [];
      input.value = '';
      notice = 'Location saved.';
      noticeIsError = false;
      applyZoneToDocument(saved.timezone);
      document.dispatchEvent(new CustomEvent('secretary:location', {detail: {...saved, source: 'picker'}}));
    } catch (error) {
      notice = error.message || 'Location could not be saved. Try again.';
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
      const response = await fetch('/api/location', {cache: 'no-store', credentials: 'same-origin'});
      if (!response.ok) return;
      const result = await goodmorningJSON(response);
      if (revision !== syncRevision || saving) return;
      if (!result.initialized || (!result.city && !result.timezone)) {
        initialized = false;
        saved = null;
        render();
        return;
      }
      const previous = saved;
      initialized = true;
      saved = {
        city: result.city || '',
        region: result.region || '',
        timezone: result.timezone || '',
        offset: result.offset || '',
      };
      render();
      if (previous && (previous.city !== saved.city || previous.timezone !== saved.timezone)) {
        applyZoneToDocument(saved.timezone);
        document.dispatchEvent(new CustomEvent('secretary:location', {detail: {...saved, source: 'picker'}}));
      }
    } catch { /* Keep the visible state during an outage. */ }
  }

  form.addEventListener('submit', event => {
    event.preventDefault();
    search(input.value);
  });
  input.addEventListener('input', () => {
    clearTimeout(debounceTimer);
    const trimmed = input.value.trim();
    if (!trimmed) {
      search('');
      return;
    }
    if (trimmed.length >= 2) {
      debounceTimer = setTimeout(() => search(trimmed), 350);
    }
  });
  input.addEventListener('keydown', event => {
    if (event.key === 'Escape' && (candidates.length || input.value)) {
      event.preventDefault();
      event.stopPropagation();
      input.value = '';
      search('');
    }
  });
  document.addEventListener('website:before-refresh', event => { if (saving) event.preventDefault(); });
  document.addEventListener('website:language', render);
  document.addEventListener('secretary:location', event => {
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
