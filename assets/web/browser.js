// Live features are separate from the lightweight saved-briefing reader.
const config = JSON.parse(document.querySelector('#browser-config').dataset.config);
const browserT = (key, values) => typeof goodmorningT === 'function' ? goodmorningT(key, values) : key;
const errorBox = document.querySelector('#generation-error');
let job = null;
let pollTimer = null;
let formSignature = '';
let polling = false;
let previewRevision = null;
let imageRevision = null;
let resolvedSections = -1;
let previewInitialized = false;
let sectionsRevealed = false;
let pendingShell = null;
const skippedSections = new Set();
let finishing = false;
let briefingRequestLanguage = null;
let pendingBriefingMutations = 0;
let queuedBriefing = null;
let queuedRecovery = null;
let queuedRegeneration = null;
let regenerationRequest = null;
document.addEventListener('website:before-refresh', event => { if (pendingBriefingMutations) event.preventDefault(); });

function queueLabel(position, depth) {
  const place = browserT('You are #{position} in line', {position});
  const line = depth > 1 ? `${browserT('In queue')} · ${place} · ${browserT('{depth} waiting', {depth})}` : `${browserT('In queue')} · ${place}`;
  return line;
}

function showBriefingQueued(position, depth) {
  document.querySelector('#generation').hidden = false;
  showMeter({state: 'queued', progress: 2});
  const status = document.querySelector('#generation-status');
  status.textContent = queueLabel(position, depth);
  status.classList.add('is-queued');
  document.querySelector('.desk-animation')?.classList.add('is-paused');
  updateDeskIcon({state: 'queued'});
}

function clearBriefingQueued() {
  document.querySelector('#generation-status').classList.remove('is-queued');
}

async function pollBriefingQueue() {
  clearTimeout(pollTimer);
  if (document.hidden || polling) return;
  polling = true;
  try {
    const waiting = await api('/api/queue');
    // An edition may already exist even if an older duplicate remains queued.
    if (queuedBriefing) {
      const current = await api(`/api/edition/${queuedBriefing.date}/${queuedBriefing.kind}`);
      if (current.job) {
        job = current.job; queuedBriefing = null; clearBriefingQueued();
        if (generate) generate.hidden = true;
        pollTimer = setTimeout(poll, 0);
        return;
      }
    }
    const mine = (waiting.queue || []).find(item =>
      (queuedBriefing && item.work === 'generate' && item.date === queuedBriefing.date && item.edition === queuedBriefing.kind) ||
      (queuedRecovery && ['recover', 'reply'].includes(item.work) && item.job === queuedRecovery));
    if (mine) {
      showBriefingQueued(mine.position, waiting.depth);
      if (queuedBriefing && generate) generate.hidden = true;
    } else if (queuedBriefing) {
      queuedBriefing = null; clearBriefingQueued();
      document.querySelector('#generation').hidden = true;
      if (generate) { generate.hidden = false; generate.disabled = false; }
      errorBox.textContent = browserT('Your queued request expired. Please try again.');
      return;
    } else if (queuedRecovery) {
      queuedRecovery = null; clearBriefingQueued();
      pollTimer = setTimeout(poll, 0);
      return;
    } else return;
  } catch (error) {
    errorBox.textContent = error.message;
  } finally { polling = false; }
  pollTimer = setTimeout(pollBriefingQueue, 2500);
}

function fragment(markup) {
  // Only escaped, typed server components arrive here, never agent-authored HTML.
  const template = document.createElement('template');
  template.innerHTML = markup;
  return template.content;
}

function sectionKey(section) {
  const tag = [...section.classList].find(
    name => !['briefing-section', 'is-working', 'is-waiting', 'is-stopped', 'is-current', 'arriving'].includes(name)
      && !name.startsWith('rank-')
  ) || '';
  const name = section.querySelector('.section-name')?.textContent.trim() || '';
  return `${tag}\0${name}`;
}

function applySectionChange(root, change, arriving) {
  const section = root.querySelector(`#section-${change.index + 1}`);
  if (!section) return;
  if (change.state === 'skipped') {
    section.hidden = true;
    section.removeAttribute('data-pending');
    section.removeAttribute('aria-busy');
    if (section.parentElement?.classList.contains('section-entry')) section.parentElement.hidden = true;
  } else {
    const ready = fragment(change.html).firstElementChild;
    section.replaceChildren(...ready.childNodes);
    section.className = ready.className + (arriving ? ' arriving' : '');
    section.removeAttribute('data-pending');
    section.removeAttribute('aria-busy');
    if (change.strip) {
      const grid = section.closest('.glance-grid');
      if (grid && !section.closest('.glance-strips')) {
        let strips = grid.querySelector(':scope > .glance-strips');
        if (!strips) {
          strips = document.createElement('div');
          strips.className = 'glance-strips';
          const topBands = [...grid.querySelectorAll(':scope > .glance-band')].filter(
            band => band.querySelector('.briefing-section:is(.celebration, .weather)')
          );
          if (topBands.length) topBands[topBands.length - 1].after(strips);
          else grid.prepend(strips);
        }
        const entry = section.parentElement?.classList.contains('section-entry') ? section.parentElement : section;
        strips.append(entry);
      }
    }
  }
}

async function updatePreview(state) {
  if (!state.preview_revision || state.preview_revision === previewRevision) return;
  const refreshImages = state.image_revision !== imageRevision;
  const after = !previewInitialized ? -1 : refreshImages ? 0 : resolvedSections;
  const preview = await api(`/api/jobs/${job}/preview?after=${after}`);
  if (!preview.revision) return;
  const article = document.querySelector('article');
  if (!article) return;
  if (!previewInitialized) {
    const heading = document.querySelector('h1');
    const subtitle = document.querySelector('.subtitle');
    heading.textContent = preview.greeting;
    subtitle.textContent = preview.opening;
    subtitle.hidden = !preview.opening;
    heading.removeAttribute('data-ui-language');
    subtitle.removeAttribute('data-ui-language');
    article.lang = preview.lang;
    heading.lang = preview.lang;
    subtitle.lang = preview.lang;
    if (preview.chips) {
      const nextChips = fragment(preview.chips).firstElementChild;
      const existingChips = document.querySelector('.plan-chips');
      if (existingChips && nextChips) existingChips.replaceWith(nextChips);
    }
    if (preview.sections) pendingShell = preview.sections;
    previewInitialized = true;
  } else {
    const heading = document.querySelector('h1');
    const subtitle = document.querySelector('.subtitle');
    if (heading && preview.greeting && heading.textContent !== preview.greeting) heading.textContent = preview.greeting;
    if (subtitle && preview.opening !== undefined && subtitle.textContent !== preview.opening) {
      subtitle.textContent = preview.opening;
      subtitle.hidden = !preview.opening;
    }
  }
  for (const change of preview.changes) {
    if (change.state === 'skipped') skippedSections.add(change.index);
  }
  if (!sectionsRevealed) {
    const hasReady = preview.changes.some(change => change.state === 'ready');
    if (hasReady) {
      const shellMarkup = pendingShell || preview.sections;
      if (shellMarkup) {
        const shell = fragment(shellMarkup);
        pendingShell = null;
        for (const index of skippedSections) applySectionChange(shell, { index, state: 'skipped' }, false);
        for (const change of preview.changes) {
          applySectionChange(shell, change, change.index >= resolvedSections);
        }
        shell.querySelector('.glance-grid')?.classList.add('is-revealing');
        article.replaceChildren(shell);
        sectionsRevealed = true;
      }
    }
  } else {
    for (const change of preview.changes) {
      applySectionChange(article, change, change.index >= resolvedSections);
    }
  }
  resolvedSections = preview.resolved;
  previewRevision = preview.revision;
  imageRevision = preview.image_revision;
  if (sectionsRevealed) document.dispatchEvent(new Event('briefing:updated'));
}

function captureReaderState(article) {
  const shownKeys = new Set(
    [...article.querySelectorAll('.briefing-section:not([data-pending]):not([hidden])')].map(sectionKey)
  );
  const loadedImages = new Map();
  for (const img of article.querySelectorAll('img[src]')) {
    const src = img.getAttribute('src');
    if (src && img.complete && img.naturalWidth > 0 && !loadedImages.has(src)) loadedImages.set(src, img);
  }
  const news = article.querySelector('[data-news]');
  const newsSection = news?.closest('.briefing-section');
  const openStories = new Set();
  const openStoryIndices = new Set();
  if (news) {
    news.querySelectorAll('.story').forEach((story, index) => {
      if (story.querySelector('.s-sum')?.open) {
        const headline = story.querySelector('.s-head')?.textContent.trim();
        if (headline) openStories.add(headline);
        openStoryIndices.add(index);
      }
    });
  }
  const newsState = news ? {
    fitUser: Boolean(newsSection?.hasAttribute('data-fit-user')),
    allOpen: Boolean(news.querySelector(':scope > .news-all')?.open),
    group: news.querySelector('.filters [aria-pressed="true"]')?.dataset.group ?? '',
    openStories,
    openStoryIndices,
  } : null;
  const taskGroups = new Map();
  let tasksFitUser = false;
  for (const section of article.querySelectorAll('.briefing-section[data-fit-user]')) {
    const projects = section.querySelectorAll('details.task-project');
    if (!projects.length) continue;
    tasksFitUser = true;
    for (const group of projects) {
      const name = group.querySelector('.project-name')?.textContent.trim();
      if (name) taskGroups.set(name, group.open);
    }
  }
  let focus = null;
  const active = document.activeElement;
  if (active && article.contains(active)) {
    if (active.matches('.news-all > summary')) focus = { kind: 'news-all' };
    else if (active.matches('[data-news] .filters button')) focus = { kind: 'news-filter', group: active.dataset.group ?? '' };
    else if (active.matches('details.task-project > summary')) {
      focus = { kind: 'task-project', name: active.querySelector('.project-name')?.textContent.trim() || '' };
    } else if (active.matches('.story .s-sum > summary')) {
      focus = { kind: 'story-summary', headline: active.closest('.story')?.querySelector('.s-head')?.textContent.trim() || '' };
    } else if (active.matches('.briefing-section')) {
      focus = { kind: 'section', key: sectionKey(active) };
    }
  }
  return { shownKeys, loadedImages, newsState, tasksFitUser, taskGroups, focus };
}

function applyReaderState(root, state) {
  for (const section of root.querySelectorAll('.briefing-section')) {
    if (state.shownKeys.has(sectionKey(section))) section.setAttribute('data-settled-section', '');
  }
  for (const nextImg of root.querySelectorAll('img[src]')) {
    const src = nextImg.getAttribute('src');
    const liveImg = src && state.loadedImages.get(src);
    if (!liveImg) continue;
    state.loadedImages.delete(src);
    for (const attr of ['alt', 'class', 'sizes', 'width', 'height', 'loading', 'decoding']) {
      const value = nextImg.getAttribute(attr);
      if (value === null) liveImg.removeAttribute(attr);
      else if (liveImg.getAttribute(attr) !== value) liveImg.setAttribute(attr, value);
    }
    const nextSrcset = nextImg.getAttribute('srcset');
    if (nextSrcset !== liveImg.getAttribute('srcset')) {
      if (nextSrcset === null) liveImg.removeAttribute('srcset');
      else liveImg.setAttribute('srcset', nextSrcset);
    }
    nextImg.replaceWith(liveImg);
  }
  if (state.newsState) {
    const nextNews = root.querySelector('[data-news]');
    if (nextNews) {
      if (state.newsState.fitUser) nextNews.closest('.briefing-section')?.setAttribute('data-fit-user', '');
      const library = nextNews.querySelector(':scope > .news-all');
      if (library && (state.newsState.fitUser || state.newsState.allOpen)) library.open = state.newsState.allOpen;
      if (state.newsState.group) {
        const filters = nextNews.querySelector('.filters');
        if (filters) {
          for (const button of filters.children) {
            button.setAttribute('aria-pressed', String(button.dataset.group === state.newsState.group));
          }
        }
      }
      if (state.newsState.openStories.size || state.newsState.openStoryIndices.size) {
        nextNews.querySelectorAll('.story').forEach((story, index) => {
          const headline = story.querySelector('.s-head')?.textContent.trim();
          const summary = story.querySelector('.s-sum');
          if (summary && (headline ? state.newsState.openStories.has(headline) : state.newsState.openStoryIndices.has(index))) {
            summary.open = true;
          }
        });
      }
    }
  }
  if (state.tasksFitUser && state.taskGroups.size) {
    for (const group of root.querySelectorAll('details.task-project')) {
      const name = group.querySelector('.project-name')?.textContent.trim();
      if (name && state.taskGroups.has(name)) {
        group.open = state.taskGroups.get(name);
        group.closest('.briefing-section')?.setAttribute('data-fit-user', '');
      }
    }
  }
}

function restoreReaderFocus(article, focus) {
  if (!focus) return;
  let target = null;
  if (focus.kind === 'news-all') target = article.querySelector('.news-all > summary');
  else if (focus.kind === 'news-filter') {
    target = [...article.querySelectorAll('[data-news] .filters button')]
      .find(button => (button.dataset.group ?? '') === focus.group);
  } else if (focus.kind === 'task-project' && focus.name) {
    target = [...article.querySelectorAll('details.task-project > summary')]
      .find(summary => (summary.querySelector('.project-name')?.textContent.trim() || '') === focus.name);
  } else if (focus.kind === 'story-summary' && focus.headline) {
    target = [...article.querySelectorAll('.story')]
      .find(story => (story.querySelector('.s-head')?.textContent.trim() || '') === focus.headline)
      ?.querySelector('.s-sum > summary');
  } else if (focus.kind === 'section') {
    target = [...article.querySelectorAll('.briefing-section:not([hidden])')]
      .find(section => sectionKey(section) === focus.key);
    if (target) target.tabIndex = -1;
  }
  target?.focus({ preventScroll: true });
}

function syncEditionSwitch(liveSwitch, nextSwitch) {
  if (!liveSwitch || !nextSwitch || liveSwitch.classList.contains('page-bar-sliding')) return;
  const liveLinks = [...liveSwitch.querySelectorAll(':scope > a.edition-link')];
  const nextLinks = [...nextSwitch.querySelectorAll(':scope > a.edition-link')];
  if (liveLinks.length === nextLinks.length && liveSwitch.children.length === nextSwitch.children.length) {
    liveLinks.forEach((link, index) => {
      const next = nextLinks[index];
      for (const attr of ['href', 'class', 'aria-current']) {
        const value = next.getAttribute(attr);
        if (value === null) link.removeAttribute(attr);
        else if (link.getAttribute(attr) !== value) link.setAttribute(attr, value);
      }
    });
    return;
  }
  liveSwitch.replaceChildren(...[...nextSwitch.childNodes].map(node => document.importNode(node, true)));
}

async function finishInPlace() {
  if (finishing) return;
  finishing = true;
  clearTimeout(pollTimer);
  const retryLater = () => {
    finishing = false;
    pollTimer = setTimeout(() => { if (job) poll(); else finishInPlace(); }, 2500);
  };
  const targetUrl = config.pinned ? `/d/${config.date}/${config.kind}` : `/${config.kind}`;
  let markup;
  try {
    const response = await fetch(targetUrl, {
      cache: 'no-store',
      credentials: 'same-origin',
      headers: { Accept: 'text/html' },
    });
    if ([408, 429, 500, 502, 503, 504].includes(response.status)) { retryLater(); return; }
    if (!response.ok) { location.reload(); return; }
    const contentType = response.headers.get('Content-Type') || '';
    if (!contentType.includes('text/html')) { location.reload(); return; }
    markup = await response.text();
  } catch {
    // Keep the streamed briefing readable on transient network failures and retry.
    retryLater();
    return;
  }
  try {
    const parsed = new DOMParser().parseFromString(markup, 'text/html');
    const nextConfigEl = parsed.querySelector('#browser-config');
    const nextConfig = nextConfigEl ? JSON.parse(nextConfigEl.dataset.config) : null;
    const nextArticle = parsed.querySelector('article');
    const nextHero = parsed.querySelector('.hero-stage > .hero');
    const article = document.querySelector('article');
    const heroStage = document.querySelector('.hero-stage');
    if (
      !nextConfig || nextConfig.missing
      || nextConfig.workspaceScope !== config.workspaceScope
      || nextConfig.date !== config.date || nextConfig.kind !== config.kind
      || !nextArticle || !nextHero || !article || !heroStage
    ) {
      location.reload();
      return;
    }

    // Anchor the reader's current section before collapsing the top generation card (#446).
    let anchor = null;
    if (window.scrollY > 2) {
      const visible = [...article.querySelectorAll('.briefing-section:not([data-pending]):not([hidden])')]
        .map(sec => ({ sec, rect: sec.getBoundingClientRect() }))
        .filter(({ rect }) => rect.bottom > 40 && rect.top < window.innerHeight)
        .sort((a, b) => a.rect.top - b.rect.top);
      const focusedSection = document.activeElement?.closest?.('.briefing-section');
      const current = (focusedSection && visible.find(entry => entry.sec === focusedSection)) || visible[0];
      if (current) {
        anchor = { key: sectionKey(current.sec), id: current.sec.id, top: current.rect.top };
      }
    }
    const readerState = captureReaderState(article);

    // Stop generation timers, polling, and pending prompts.
    clearTimeout(pollTimer);
    if (meter.tick) { clearInterval(meter.tick); meter.tick = null; }
    meter.running = false;
    queuedBriefing = null;
    queuedRecovery = null;
    pruneCheckins([]);
    const finishedJob = nextConfig.job || job;
    job = null;
    regenerationRequest = null;
    Object.assign(config, nextConfig, { missing: false, job: finishedJob });
    const configEl = document.querySelector('#browser-config');
    if (configEl) configEl.dataset.config = JSON.stringify(config);

    // Sync title, navigation, and week-picker pills.
    const nextTitle = parsed.querySelector('title');
    if (nextTitle) {
      document.title = parsed.title;
      const liveTitle = document.querySelector('title');
      if (liveTitle) {
        const uiTitle = nextTitle.getAttribute('data-ui-title');
        if (uiTitle === null) liveTitle.removeAttribute('data-ui-title');
        else liveTitle.setAttribute('data-ui-title', uiTitle);
      }
    }
    const liveWeek = document.querySelector('.week-picker');
    const nextWeek = parsed.querySelector('.week-picker');
    if (liveWeek && nextWeek) {
      liveWeek.replaceChildren(...[...nextWeek.childNodes].map(node => document.importNode(node, true)));
    }
    syncEditionSwitch(document.querySelector('.edition-switch'), parsed.querySelector('.edition-switch'));

    // Update hero heading, opening, and metadata in place while keeping the live avatar node.
    const liveH1 = heroStage.querySelector('.hero h1');
    const nextH1 = nextHero.querySelector('h1');
    if (liveH1 && nextH1) {
      liveH1.replaceChildren(...[...nextH1.childNodes].map(node => document.importNode(node, true)));
      liveH1.removeAttribute('data-ui-language');
      liveH1.setAttribute('data-content', '');
      const lang = nextH1.getAttribute('lang');
      if (lang) liveH1.lang = lang;
    }
    const liveSubtitle = heroStage.querySelector('.hero .subtitle');
    const nextSubtitle = nextHero.querySelector('.subtitle');
    if (liveSubtitle && nextSubtitle) {
      liveSubtitle.replaceChildren(...[...nextSubtitle.childNodes].map(node => document.importNode(node, true)));
      liveSubtitle.removeAttribute('data-ui-language');
      liveSubtitle.setAttribute('data-content', '');
      liveSubtitle.hidden = nextSubtitle.hidden || !nextSubtitle.textContent.trim();
      const lang = nextSubtitle.getAttribute('lang');
      if (lang) liveSubtitle.lang = lang;
    }
    const liveMeta = heroStage.querySelector('.hero .hero-meta');
    const nextMeta = nextHero.querySelector('.hero-meta');
    if (liveMeta && nextMeta) {
      const existingActions = liveMeta.querySelector('.briefing-actions');
      const items = [];
      for (const child of nextMeta.children) {
        if (child.classList.contains('briefing-actions') && existingActions) {
          const button = existingActions.querySelector('#regenerate');
          const nextButton = child.querySelector('#regenerate');
          if (button && nextButton) {
            button.hidden = nextButton.hidden;
            button.disabled = nextButton.disabled;
            button.title = nextButton.title;
          }
          items.push(existingActions);
        } else {
          items.push(document.importNode(child, true));
        }
      }
      liveMeta.replaceChildren(...items);
    }
    if (parsed.querySelector('#regenerate-dialog') && !document.querySelector('#regenerate-dialog')) {
      document.body.append(document.importNode(parsed.querySelector('#regenerate-dialog'), true));
    }
    for (const id of ['regeneration-status', 'regeneration-error']) {
      if (parsed.querySelector('#' + id) && !document.querySelector('#' + id)) {
        article.before(document.importNode(parsed.querySelector('#' + id), true));
      }
    }
    wireRegenerate();

    // Remove the generation desk, plan chips, and prompt container to reveal the finished header.
    heroStage.querySelector('.generation-desk')?.remove();
    heroStage.querySelector('.plan-chips')?.remove();
    document.querySelector('#agent-questions')?.remove();
    const liveHero = heroStage.querySelector(':scope > .hero');
    if (liveHero) {
      liveHero.classList.remove('is-settling');
      liveHero.classList.add('is-settling');
      liveHero.addEventListener('animationend', () => liveHero.classList.remove('is-settling'), { once: true });
    }

    // Apply the finished edition sections and preserve loaded images and reader toggles.
    const imported = document.createDocumentFragment();
    for (const node of nextArticle.childNodes) imported.append(document.importNode(node, true));
    applyReaderState(imported, readerState);
    for (const attr of ['lang', 'aria-label', 'data-ui-aria-label']) {
      const value = nextArticle.getAttribute(attr);
      if (value === null) article.removeAttribute(attr);
      else article.setAttribute(attr, value);
    }
    article.removeAttribute('data-ui-language');
    article.setAttribute('data-content', '');
    article.replaceChildren(imported);
    sectionsRevealed = true;
    pendingShell = null;

    if (typeof goodmorningLanguage === 'string' && parsed.documentElement.lang !== goodmorningLanguage && typeof applyWebsiteLanguage === 'function') {
      applyWebsiteLanguage(goodmorningLanguage);
    }

    // Place columns synchronously and re-initialize briefing.js / idea-cards.js before restoring scroll.
    document.dispatchEvent(new Event('briefing:updated'));
    document.dispatchEvent(new Event('activity:refresh'));

    if (anchor) {
      const matched = [...article.querySelectorAll('.briefing-section:not([hidden])')]
        .find(sec => sectionKey(sec) === anchor.key)
        || (anchor.id && article.querySelector('#' + CSS.escape(anchor.id)));
      if (matched) {
        const delta = matched.getBoundingClientRect().top - anchor.top;
        if (Math.abs(delta) > 0.5) window.scrollBy({ top: delta, behavior: 'instant' });
      }
    }
    restoreReaderFocus(article, readerState.focus);

    try { navigator.serviceWorker?.controller?.postMessage({ type: 'refresh-offline' }); }
    catch { /* Offline cache refresh is best-effort. */ }
  } catch {
    location.reload();
  }
}

// The bar eases to the server's position, then creeps toward the current step's
// ceiling while work runs, so long steps still show movement without overstating.
const meter = {shown: 0, target: 0, cap: 0, running: false, elapsed: null, at: 0, tick: null};
const calm = matchMedia('(prefers-reduced-motion: reduce)');

function showMeter(state) {
  meter.running = ['running', 'starting'].includes(state.state);
  meter.target = state.progress;
  meter.cap = Math.max(state.progress, meter.running && state.progress_cap || 0);
  meter.elapsed = meter.running && Number.isFinite(state.elapsed) ? state.elapsed : null;
  meter.at = performance.now();
  meter.tick ||= setInterval(stepMeter, 250);
  stepMeter();
}

function stepMeter() {
  const bar = document.querySelector('#generation-progress');
  if (!bar) {
    if (meter.tick) { clearInterval(meter.tick); meter.tick = null; }
    return;
  }
  // Never moves backwards: a pause keeps the bar where it was.
  if (calm.matches || meter.shown < meter.target - 30) meter.shown = Math.max(meter.shown, meter.target);
  else if (meter.shown < meter.target) meter.shown = Math.min(meter.target, meter.shown + Math.max(.2, (meter.target - meter.shown) * .25));
  else if (meter.running && meter.shown < meter.cap) meter.shown += (meter.cap - meter.shown) / 120;
  bar.value = meter.shown;
  const clock = document.querySelector('#generation-elapsed');
  if (!clock || meter.elapsed === null) { if (clock) clock.textContent = ''; return; }
  const seconds = meter.elapsed + Math.floor((performance.now() - meter.at) / 1000);
  const time = seconds < 60 ? browserT('{seconds} s', {seconds})
    : browserT('{minutes} min {seconds} s', {minutes: Math.floor(seconds / 60), seconds: String(seconds % 60).padStart(2, '0')});
  clock.textContent = browserT('Working for {time}', {time});
}

const GEN_SCENES = {
  weather: 'weather',
  schedule: 'schedule',
  tomorrow: 'schedule',
  tasks: 'tasks',
  'must-do': 'tasks',
  'nice-to-do': 'tasks',
  'still-open': 'tasks',
  news: 'news',
  attention: 'attention',
  reminders: 'attention',
  notes: 'attention',
  today: 'today',
  anime: 'anime',
  games: 'games',
  stocks: 'stocks',
  letter: 'letter',
};

function deskSceneFor(state, pending) {
  const fallback = config.kind === 'gn' ? 'desk-evening' : 'desk-morning';
  if (state?.scene && Object.hasOwn(GEN_SCENES, state.scene)) return GEN_SCENES[state.scene];
  let tag = state?.section || '';
  if (!tag && pending?.length) {
    tag = [...pending[0].classList].find(name => Object.hasOwn(GEN_SCENES, name)) || '';
  }
  return GEN_SCENES[tag] || fallback;
}

function updateDeskIcon(state, pending) {
  const anim = document.querySelector('.desk-animation');
  const icon = anim?.querySelector('.desk-icon');
  if (!anim || !icon) return;
  const scene = deskSceneFor(state, pending);
  if (anim.dataset.scene === scene) return;
  anim.dataset.scene = scene;
  const src = config.genIcons?.[scene] || `/icons/gen-${scene}.png`;
  if (icon.getAttribute('src') !== src) icon.src = src;
}

function sectionActivity(state) {
  const pending = [...document.querySelectorAll('.briefing-section[data-pending]:not([hidden])')]
    .sort((a, b) => Number(a.id.slice(8)) - Number(b.id.slice(8)));
  updateDeskIcon(state, pending);
  const running = ['running', 'starting'].includes(state.state);
  const chips = [...document.querySelectorAll('.plan-chips li')];
  if (sectionsRevealed) {
    chips.forEach(chip => {
      const section = document.querySelector('#' + chip.dataset.section);
      chip.classList.toggle('is-done', Boolean(section && !section.hasAttribute('data-pending')));
      chip.classList.toggle('is-working', running && section === pending[0]);
      chip.hidden = Boolean(section?.hidden);
    });
  } else {
    let workingAssigned = false;
    chips.forEach((chip, index) => {
      const skipped = skippedSections.has(index);
      chip.hidden = skipped;
      chip.classList.remove('is-done');
      const active = running && !skipped && !workingAssigned;
      chip.classList.toggle('is-working', active);
      if (active) workingAssigned = true;
    });
  }
  const planChips = document.querySelector('.plan-chips');
  if (planChips) planChips.hidden = chips.length > 0 && !chips.some(chip => !chip.hidden);
  pending.forEach((section, index) => {
    section.classList.toggle('is-working', index === 0 && running);
    section.classList.toggle('is-waiting', index === 0 && state.state === 'waiting');
    section.classList.toggle('is-stopped', index === 0 && ['stopped', 'uncertain'].includes(state.state));
    const target = section.querySelector('.section-loading-label');
    if (index === 0 && running && state.step_label) {
      // Already in the request's language; keep it out of the page's retranslation.
      delete target.dataset.uiText;
      target.textContent = state.step_label;
      return;
    }
    const label = index > 0 ? 'Waiting its turn'
      : state.state === 'waiting' ? 'Waiting for your answer'
      : ['stopped', 'uncertain'].includes(state.state) ? 'Preparation paused · check the briefing session'
      : resolvedSections === -1 ? 'Getting your plans ready' : 'Preparing this section';
    target.dataset.uiText=label;
    target.textContent=browserT(label);
  });
}

async function api(path, body) {
  if (body !== undefined) pendingBriefingMutations++;
  try { return await requestAPI(path, body); }
  finally {
    if (body !== undefined) {
      pendingBriefingMutations--;
      document.dispatchEvent(new Event('activity:refresh'));
    }
  }
}

async function requestAPI(path, body) {
  const response = await fetch(path, body === undefined ? {} : {
    method: 'POST', headers: { 'Content-Type': 'application/json', 'X-Briefing-CSRF': config.csrf },
    body: JSON.stringify(body)
  });
  const data = await goodmorningJSON(response);
  if (!response.ok) throw new Error(data.error || browserT('The secretary could not be reached.'));
  return data;
}

function element(tag, text, className) {
  const node = document.createElement(tag);
  if (text) node.textContent = text;
  if (className) node.className = className;
  return node;
}

async function pollRegenerationQueue() {
  clearTimeout(pollTimer);
  if (document.hidden || !queuedRegeneration) return;
  if (polling) { pollTimer = setTimeout(pollRegenerationQueue, 250); return; }
  polling = true;
  try {
    const waiting = await api('/api/queue');
    const current = await api(`/api/edition/${config.date}/${config.kind}`);
    if (current.job && current.job !== queuedRegeneration.previous) { location.reload(); return; }
    const mine = (waiting.queue || []).find(item => item.work === 'regenerate' && item.date === config.date && item.edition === config.kind);
    if (mine) {
      document.querySelector('#regeneration-status').textContent = queueLabel(mine.position, waiting.depth);
    } else {
      queuedRegeneration = null;
      document.querySelector('#regeneration-status').textContent = '';
      regenerate.disabled = false;
      document.querySelector('#regeneration-error').textContent = browserT('Regeneration did not start. Refresh the briefing before trying again.');
      return;
    }
  } catch (error) { document.querySelector('#regeneration-error').textContent = error.message; }
  finally { polling = false; }
  pollTimer = setTimeout(pollRegenerationQueue, 2500);
}

function questionForm(info) {
  if (info.checkin) return nightCheckin(info);
  return secretaryQuestion(info, replyToAgent, refreshAnswers, briefingRequestLanguage);
}

// The evening check-in asks one plain question per due item, then shows every
// not-yet-due item at once. Answers map onto the unchanged preflight form.
const checkinStates = new Map();
const checkinOpened = new Set();
const checkinDialogs = new Map();
// Answers also stay on this device, so a reload or a visit elsewhere does not lose them.
// Saving clears them; abandoned ones expire after three days. They belong to this sign-in:
// answers from any other sign-in are removed here, and auth.js removes them all when the account leaves.
const checkinPrefix = 'goodmorningCheckin:';
const checkinScope = checkinPrefix + config.workspaceScope + ':';
function savedCheckin(key) { try { return JSON.parse(localStorage.getItem(key)); } catch { return null; } }
function carriedCheckinText(id) {
  const match = /^preflight_([a-f0-9]{32})(?:_\d+)?$/.exec(id);
  if (!match) return '';
  const base = checkinScope + 'preflight_' + match[1];
  let best = null;
  try {
    for (const key of Object.keys(localStorage)) {
      if (key !== base && !key.startsWith(base + '_')) continue;
      const entry = savedCheckin(key);
      if (entry && typeof entry.text === 'string' && (!best || (entry.at || 0) > (best.at || 0))) best = entry;
    }
  } catch { /* Storage is unavailable. */ }
  return best ? best.text : '';
}
function clearCheckinDrafts(id) {
  try {
    const match = /^preflight_([a-f0-9]{32})(?:_\d+)?$/.exec(id);
    const base = match ? checkinScope + 'preflight_' + match[1] : null;
    for (const key of Object.keys(localStorage)) {
      if (key === checkinScope + id || (base && (key === base || key.startsWith(base + '_')))) localStorage.removeItem(key);
    }
  } catch { /* Expiry removes it later. */ }
}
function storeCheckin(id, state) {
  try { localStorage.setItem(checkinScope + id, JSON.stringify({ ...state, early: [...state.early], at: Date.now() })); } catch { /* Answers still last until the page closes. */ }
}
try {
  for (const key of Object.keys(localStorage)) {
    if (key.startsWith(checkinPrefix) && !(key.startsWith(checkinScope) && savedCheckin(key)?.at > Date.now() - 3 * 864e5)) localStorage.removeItem(key);
  }
} catch { /* Storage is unavailable. */ }
// A refreshed task list or a queued reply replaces the form; its dialog must go too.
function pruneCheckins(keep) {
  for (const [id, dialog] of checkinDialogs) if (!keep.includes(id)) { dialog.remove(); checkinDialogs.delete(id); }
}
function nightCheckin(info) {
  const make = element, t = browserT;
  const field = key => info.fields.find(item => item.key === key);
  const due = field('completed'), early = field('completed_longterm'), details = field('details');
  const dueItems = due ? due.options.filter(option => option.value !== 'none') : [];
  const tidyItems = info.fields.filter(item => item.tidy);
  const alreadyDone = Array.isArray(info.already_done) ? info.already_done : [];
  const steps = [dueItems.length && 'due', early && 'early', tidyItems.length && 'tidy', 'details'].filter(Boolean);
  // Custom schedules on a rest day join the optional list, which then covers more than early finishes.
  const extras = early?.options.some(option => option.rest);
  if (!checkinStates.has(info.id)) {
    const saved = savedCheckin(checkinScope + info.id);
    const base = saved || {};
    const text = typeof base.text === 'string' ? base.text : (saved ? '' : carriedCheckinText(info.id));
    checkinStates.set(info.id, { step: base.step || 0, index: base.index || 0, verdicts: base.verdicts || {}, early: new Set(base.early), openEarly: new Set(), tidy: base.tidy || {}, text });
  }
  const state = checkinStates.get(info.id);
  if (!state.openEarly) state.openEarly = new Set();
  const remember = () => storeCheckin(info.id, state);

  const launcher = make('section', '', 'agent-form checkin-launcher');
  const open = make('button', '', 'checkin-primary'); open.type = 'button';
  launcher.append(make('h2', t('Your secretary is waiting for you')),
    make('p', t('Answer a few quick questions about today, then your secretary writes your briefing.')), open);
  // The dialog lives outside the polled question area so a refresh cannot remove it mid-answer.
  if (!checkinDialogs.has(info.id)) {
    const created = make('dialog', '', 'checkin'); created.setAttribute('aria-label', info.title);
    document.body.append(created); checkinDialogs.set(info.id, created);
  }
  const dialog = checkinDialogs.get(info.id);
  open.addEventListener('click', () => dialog.showModal());
  dialog.onclose = () => { open.textContent = t('Continue check-in'); };
  dialog.onkeydown = event => {
    if (steps[state.step] !== 'due' || event.ctrlKey || event.metaKey || event.altKey) return;
    if (event.key === 'y') answer(true); else if (event.key === 'n') answer(false);
  };

  let advancing = false;
  function answer(done) {
    if (advancing || steps[state.step] !== 'due' || !dueItems[state.index]) return;
    advancing = true;
    state.verdicts[dueItems[state.index].value] = done;
    remember();
    const next = dueItems.findIndex(option => !(option.value in state.verdicts));
    dialog.querySelector('.checkin-card')?.classList.add(done ? 'is-done' : 'is-not-done');
    dialog.querySelectorAll('.checkin-verdict button').forEach(btn => { btn.disabled = true; });
    setTimeout(() => {
      advancing = false;
      if (steps[state.step] !== 'due') return;
      if (next < 0) { state.step++; state.index = 0; } else state.index = next;
      render();
    }, 260);
  }
  function wins() {
    const done = dueItems.filter(option => state.verdicts[option.value]);
    const notDone = dueItems.filter(option => state.verdicts[option.value] === false);
    const earlyDone = early ? early.options.filter(option => state.early.has(option.value)) : [];
    const tidyDone = tidyItems.filter(item => state.tidy[item.key] === 'done');
    return { done, notDone, earlyDone, tidyDone };
  }
  function footer(...buttons) { const row = make('div', '', 'checkin-footer'); row.append(...buttons); return row; }
  function button(text, action, primary) {
    const node = make('button', text, primary ? 'checkin-primary' : 'checkin-secondary'); node.type = 'button';
    node.addEventListener('click', action); return node;
  }
  function back() { return state.step ? button(t('Back'), () => { state.step--; state.index = 0; render(); }) : make('span'); }

  function render() {
    remember();
    const body = [];
    const head = make('header', '', 'checkin-head');
    const close = make('button', '', 'checkin-close'); close.type = 'button'; close.setAttribute('aria-label', t('Close'));
    close.innerHTML = '<svg viewBox="0 0 20 20" width="18" height="18" fill="none" aria-hidden="true"><path d="m6 6 8 8m0-8-8 8" stroke="currentColor" stroke-width="1.6" stroke-linecap="round"/></svg>';
    close.addEventListener('click', () => dialog.close());
    const avatar = document.querySelector('img[src*="desk-secretary"][src*="profile"]');
    if (avatar) { const image = avatar.cloneNode(); image.className = 'checkin-avatar'; image.alt = ''; head.append(image); }
    head.append(make('h2', info.title), close);
    const stepper = make('ol', '', 'checkin-steps');
    const names = { due: t('Due today'), early: extras ? t('Extras') : t('Finished early?'), tidy: t('Tidy-up'), details: t('Anything else') };
    steps.forEach((name, index) => {
      const item = make('li', names[name]);
      if (index === state.step) item.setAttribute('aria-current', 'step'); else if (index < state.step) item.className = 'is-past';
      stepper.append(item);
    });
    body.push(head);
    if (steps.length > 1) body.push(stepper);
    const step = steps[state.step];
    const { done, notDone, earlyDone, tidyDone } = wins();
    if (step === 'due') {
      const option = dueItems[state.index];
      const leadText = alreadyDone.length
        ? (dueItems.length === 1
          ? t('One thing left to check for today. Did you get it done?')
          : t('{count} things left to check for today. Did you get each one done?', { count: dueItems.length }))
        : (dueItems.length === 1
          ? t('One thing was planned for today. Did you get it done?')
          : t('{count} things were planned for today. Did you get each one done?', { count: dueItems.length }));
      body.push(make('p', leadText, 'checkin-lead'));
      if (alreadyDone.length) {
        body.push(make('p', '✓ ' + t('{count} already done today', { count: alreadyDone.length }), 'checkin-already-done'));
      }
      const card = make('div', '', 'checkin-card');
      card.append(make('p', t('{index} of {total}', { index: state.index + 1, total: dueItems.length }), 'checkin-eyebrow'), make('h3', option.label));
      if (option.description) card.append(make('p', option.description, 'checkin-meta'));
      const choices = make('div', '', 'checkin-verdict');
      const no = button(t('Not done'), () => answer(false)), yes = button(t('Done'), () => answer(true), true);
      no.append(make('kbd', 'N')); yes.append(make('kbd', 'Y'));
      if (state.verdicts[option.value] === true) yes.setAttribute('aria-pressed', 'true');
      if (state.verdicts[option.value] === false) no.setAttribute('aria-pressed', 'true');
      choices.append(no, yes); card.append(choices); body.push(card);
      const answered = make('ul', '', 'checkin-answered');
      dueItems.forEach((item, index) => {
        if (!(item.value in state.verdicts) || index === state.index) return;
        const row = make('li', '', state.verdicts[item.value] ? 'is-done' : 'is-not-done');
        const change = button(item.label, () => { state.index = index; render(); });
        change.prepend(make('span', state.verdicts[item.value] ? '✓' : '–', 'checkin-mark'));
        row.append(change); answered.append(row);
      });
      body.push(answered);
      setTimeout(() => dialog.querySelector('.checkin-verdict .checkin-primary')?.focus(), 0);
    } else if (step === 'early') {
      body.push(make('h3', extras ? t('Anything extra today?') : t('Anything finished early?'), 'checkin-title'),
        make('p', extras ? t('Tap a group if you did something extra—otherwise skip.')
          : t('Tap a group if you got ahead—otherwise skip straight past.'), 'checkin-lead'));
      const board = make('div', '', 'checkin-early-list');
      const grouped = new Map();
      for (const option of early.options) {
        const name = option.group || t('Other tasks');
        if (!grouped.has(name)) grouped.set(name, []);
        grouped.get(name).push(option);
      }
      const earlyCount = () => !state.early.size ? ''
        : extras ? t('{count} extra today', { count: state.early.size })
          : t('{count} finished early', { count: state.early.size });
      const count = make('span', earlyCount(), 'checkin-count');
      const nextBtn = button(state.early.size ? t('Next') : t('Skip'), () => { state.step++; render(); }, true);
      for (const [name, options] of grouped) {
        const group = make('details', '', 'checkin-group checkin-early-group');
        group.open = state.openEarly.has(name);
        const summary = make('summary');
        const label = make('span', name, 'checkin-group-title');
        const badge = make('span', '', 'checkin-group-count');
        const updateBadge = () => {
          const picked = options.filter(option => state.early.has(option.value)).length;
          group.classList.toggle('has-picked', picked > 0);
          badge.classList.toggle('is-picked', picked > 0);
          badge.textContent = picked > 0
            ? '✓ ' + t('{done} of {total} done', { done: picked, total: options.length })
            : String(options.length);
        };
        updateBadge();
        summary.append(label, badge);
        const itemsWrap = make('div', '', 'checkin-early-items');
        for (const option of options) {
          const item = make('label', '', 'checkin-item');
          const box = make('input'); box.type = 'checkbox'; box.checked = state.early.has(option.value);
          box.addEventListener('change', () => {
            box.checked ? state.early.add(option.value) : state.early.delete(option.value);
            remember();
            updateBadge();
            count.textContent = earlyCount();
            nextBtn.textContent = state.early.size ? t('Next') : t('Skip');
          });
          const text = make('span', option.label); if (option.description) text.append(make('small', option.description));
          item.append(box, text); itemsWrap.append(item);
        }
        group.addEventListener('toggle', () => {
          group.open ? state.openEarly.add(name) : state.openEarly.delete(name);
        });
        group.append(summary, itemsWrap);
        board.append(group);
      }
      body.push(board, footer(back(), count, nextBtn));
    } else if (step === 'tidy') {
      body.push(make('h3', t('A quick tidy-up (optional)'), 'checkin-title'),
        make('p', t('These have been open a while. Choose what to do with each, or skip—nothing changes unless you pick.'), 'checkin-lead'));
      const board = make('div', '', 'checkin-board');
      for (const item of tidyItems) {
        const group = make('section', '', 'checkin-group checkin-tidy');
        group.append(make('h4', item.title));
        if (item.description) group.append(make('p', item.description, 'checkin-meta'));
        for (const option of item.options) {
          const choice = make('label', '', 'checkin-item');
          const radio = make('input'); radio.type = 'radio'; radio.name = item.key; radio.checked = state.tidy[item.key] === option.value;
          radio.addEventListener('change', () => { state.tidy[item.key] = option.value; remember(); });
          const text = make('span', option.label); if (option.description) text.append(make('small', option.description));
          choice.append(radio, text); group.append(choice);
        }
        board.append(group);
      }
      body.push(board, footer(back(), button(t('Next'), () => { state.step++; render(); }, true)));
    } else {
      body.push(make('h3', details.title, 'checkin-title'));
      if (details.description) body.push(make('p', details.description, 'checkin-lead'));
      const text = make('textarea'); text.value = state.text; text.placeholder = details.placeholder || '';
      text.setAttribute('aria-label', details.title);
      text.addEventListener('input', () => { state.text = text.value; remember(); });
      body.push(text);
      const total = alreadyDone.length + done.length + earlyDone.length + tidyDone.length;
      if (steps.length > 1 || alreadyDone.length > 0) {
        const summary = make('div', '', 'checkin-summary');
        summary.append(make('p', total ? t('{count} done today', { count: total }) : t('A quiet day. Thanks for checking in.'), 'checkin-total'));
        const list = make('ul');
        for (const title of alreadyDone) list.append(make('li', '✓ ' + title + ' · ' + t('ticked earlier'), 'is-done'));
        for (const option of done) list.append(make('li', '✓ ' + option.label, 'is-done'));
        for (const option of earlyDone) list.append(make('li', '★ ' + option.label, 'is-early'));
        for (const item of tidyDone) list.append(make('li', '✓ ' + item.title, 'is-done'));
        for (const option of notDone) list.append(make('li', '– ' + option.label + ' · ' + t('stays open'), 'is-not-done'));
        summary.append(list); body.push(summary);
      }
      const error = make('p', '', 'checkin-error'); error.setAttribute('role', 'alert');
      const save = button(t('Save and write my briefing'), async () => {
        // Forms saved before project progress notes were removed still list them; send them empty.
        const answer = Object.fromEntries(info.fields.map(item => [item.key, '']));
        answer.details = state.text.trim() || details.options[0].value;
        if (due) answer.completed = done.length ? done.map(option => option.value) : ['none'];
        if (early) answer.completed_longterm = earlyDone.map(option => option.value);
        for (const item of tidyItems) answer[item.key] = state.tidy[item.key] || '';
        save.disabled = true;
        try {
          const result = await replyToAgent('form', info.id, { answer });
          clearCheckinDrafts(info.id);
          launcher.remove();
          // A queued reply is not saved yet; the page's queue status says so instead.
          if (result.queued) { pruneCheckins([]); refreshAnswers(); return; }
          checkinDialogs.delete(info.id);  // Let the thank-you stay while the page refreshes.
          dialog.classList.add('is-saved');
          dialog.replaceChildren(make('p', total ? '✨' : '☾', 'checkin-burst'),
            make('h2', total ? t('{count} done today', { count: total }) : t('Thanks for checking in')),
            make('p', t('Your secretary is writing tonight’s briefing now.'), 'checkin-lead'));
          setTimeout(() => { dialog.close(); dialog.remove(); refreshAnswers(); }, 1800);
        } catch (failure) { error.textContent = failure.message; save.disabled = false; }
      }, true);
      body.push(error, footer(back(), save));
    }
    dialog.replaceChildren(...body);
  }
  render();
  open.textContent = checkinOpened.has(info.id) ? t('Continue check-in') : t('Start check-in');
  if (!checkinOpened.has(info.id)) { checkinOpened.add(info.id); setTimeout(() => { if (dialog.isConnected) dialog.showModal(); }, 300); }
  return launcher;
}

function permissionForm(info) {
  return secretaryPermission(info, replyToAgent, refreshAnswers, briefingRequestLanguage);
}

async function replyToAgent(category, id, body) {
  const result = await api(`/api/jobs/${job}/${category}/${id}/reply`, body);
  if (result.queued) {
    queuedRecovery = result.job || job;
    showBriefingQueued(result.position, result.depth);
  }
  return result;
}
function refreshAnswers() { formSignature = ''; if (queuedRecovery) pollBriefingQueue(); else poll(); }

async function poll() {
  clearTimeout(pollTimer);
  if (queuedRegeneration) { pollRegenerationQueue(); return; }
  if (!job || document.hidden || polling) return;
  polling = true;
  try {
    const state = await api(`/api/jobs/${job}`);
    if (state.state === 'ready') { await finishInPlace(); return; }
    if (regenerate) {
      regenerate.hidden = false;
      regenerate.disabled = !state.regeneratable || !!queuedRegeneration;
      regenerate.title = state.regeneratable ? '' : browserT(state.state === 'uncertain'
        ? 'A request may still be running. Ask your administrator to check it before regenerating.'
        : 'Finish or stop the existing session and resolve pending inputs before regenerating');
    }
    if (state.reservation_required === false) {
      const waiting = await api('/api/queue');
      const mine = (waiting.queue || []).find(item => item.work === 'reply' && item.job === job);
      if (mine) {
        queuedRecovery = job;
        document.querySelector('#agent-questions').replaceChildren();
        pruneCheckins([]);
        formSignature = '';
        showBriefingQueued(mine.position, waiting.depth);
        pollTimer = setTimeout(pollBriefingQueue, 2500);
        return;
      }
    }
    briefingRequestLanguage = state.language;
    document.querySelector('#generation').hidden = false;
    showMeter(state);
    const statusNote = state.reservation_required === false
      ? (state.label && !/[.!?。！？…:：]$/.test(state.label) ? ' · ' : ' ')
        + browserT('Take your time. Other requests can continue while you decide.')
      : '';
    document.querySelector('#generation-status').textContent = state.label + statusNote;
    document.querySelector('#generation-status').classList.remove('is-queued');
    const languageNote = document.querySelector('#request-language-note');
    if (languageNote) languageNote.textContent = state.language && typeof goodmorningLanguage !== 'undefined' && state.language !== goodmorningLanguage
      ? browserT('This request is finishing in {language}. New requests use your current website language.',{language:browserT(state.language==='zh-CN'?'Simplified Chinese':'English')}) : '';
    document.querySelector('.desk-animation').classList.toggle('is-paused', state.state !== 'running' && state.state !== 'starting');
    await updatePreview(state);
    sectionActivity(state);
    const signature = JSON.stringify([state.forms, state.permissions]);
    if (signature !== formSignature) {
      const questions = document.querySelector('#agent-questions');
      questions.replaceChildren(...state.forms.map(questionForm), ...state.permissions.map(permissionForm));
      pruneCheckins(state.forms.map(form => form.id));
      formSignature = signature;
    }
    errorBox.textContent = state.preview_error || '';
    let recover = document.querySelector('#recover');
    if (state.recovery && !recover) {
      recover = element('button', browserT(state.recovery));
      recover.id = 'recover'; recover.type = 'button';
      errorBox.before(recover);
      recover.addEventListener('click', async () => {
        recover.disabled = true; errorBox.textContent = '';
        try {
          const outcome = await api(`/api/jobs/${job}/recover`, { id: crypto.randomUUID().replaceAll('-', '') });
          if (outcome && outcome.queued) {
            queuedRecovery = outcome.job || job;
            showBriefingQueued(outcome.position, outcome.depth);
            pollBriefingQueue();
            return;
          }
          formSignature = ''; poll();
        } catch (error) {
          errorBox.textContent = error.message;
          recover.disabled = false;
        }
      });
    }
    if (recover) {
      recover.hidden = !state.recovery;
      recover.disabled = false;
      if (state.recovery) { recover.dataset.uiText=state.recovery;recover.textContent = browserT(state.recovery); }
    }
    if (['stopped','uncertain'].includes(state.state)) return;
  } catch (error) {
    errorBox.textContent = error.message;
    document.querySelector('.desk-animation')?.classList.add('is-paused');
    sectionActivity({ state: 'uncertain' });
  }
  finally { polling = false; }
  pollTimer = setTimeout(poll, 2500);
}

async function checkDay() {
  if (document.hidden || config.pinned) return;
  try {
    const day = await api('/api/day');
    if (day.date !== config.date) location.replace(`/${config.kind}`);
  } catch { /* Reading cached content stays possible during an outage. */ }
}

const generate = document.querySelector('#generate');
let regenerate = null;
let regenerationDialog = null;
function wireRegenerate() {
  regenerate = document.querySelector('#regenerate');
  regenerationDialog = document.querySelector('#regenerate-dialog');
  if (regenerate && !regenerate.dataset.wired) {
    regenerate.dataset.wired = 'true';
    regenerate.addEventListener('click', () => {
      regenerationDialog.returnValue = '';
      regenerationDialog.showModal();
    });
  }
  if (regenerationDialog && !regenerationDialog.dataset.wired) {
    regenerationDialog.dataset.wired = 'true';
    regenerationDialog.addEventListener('close', async () => {
      if (regenerationDialog.returnValue !== 'regenerate') return;
      regenerate.disabled = true;
      const errors = document.querySelector('#regeneration-error');
      errors.textContent = '';
      // Keep the same request key if the response is lost; never create another attempt automatically.
      regenerationRequest ||= {date: config.date, kind: config.kind, previous: job || config.job, id: crypto.randomUUID().replaceAll('-', '')};
      const body = regenerationRequest;
      try {
        const result = await api('/api/regenerate', body);
        if (result.queued) {
          queuedRegeneration = body;
          pollRegenerationQueue();
        } else location.reload();
      } catch (error) { errors.textContent = error.message; regenerate.disabled = false; }
    });
  }
}
wireRegenerate();
generate?.addEventListener('click', async () => {
  generate.disabled = true; generate.hidden = true; errorBox.textContent = '';
  // Show progress before the request returns; the first status replaces it (#370).
  const generation = document.querySelector('#generation');
  generation.hidden = false;
  showMeter({state: 'starting', progress: 2});
  sectionActivity({state: 'starting'});
  document.querySelector('#generation-status').textContent = browserT('Opening your secretary’s desk');
  try {
    const result = await api('/api/generate', { date: config.date, kind: config.kind });
    if (result.ready) { await finishInPlace(); return; }
    if (result.queued) {
      queuedBriefing = {date: config.date, kind: config.kind};
      showBriefingQueued(result.position, result.depth);
      sectionActivity({state: 'queued'});
      pollBriefingQueue();
      return;
    }
    job = result.job; poll();
  } catch (error) {
    meter.running = false; generation.hidden = true; generate.hidden = false; generate.disabled = false;
    sectionActivity({state: 'idle'});
    errorBox.textContent = error.message;
  }
});

async function resume() {
  if (regenerate) {
    try {
      const waiting = await api('/api/queue');
      const mine = (waiting.queue || []).find(item => item.work === 'regenerate' && item.date === config.date && item.edition === config.kind);
      if (mine) {
        queuedRegeneration = {previous: mine.previous};
        regenerate.hidden = false; regenerate.disabled = true;
        pollRegenerationQueue();
        return;
      }
    } catch { /* Server checks remain authoritative when queue status is unavailable. */ }
  }
  if (!config.missing) return;
  try {
    const current = await api(`/api/edition/${config.date}/${config.kind}`);
    if (current.job) { job = current.job; if (generate) generate.hidden = true; poll(); return; }
  } catch (error) { errorBox.textContent = error.message; return; }
  try {
    const waiting = await api('/api/queue');
    const mine = (waiting.queue || []).find(item => item.work === 'generate' && item.date === config.date && item.edition === config.kind);
    if (mine) {
      queuedBriefing = {date: config.date, kind: config.kind};
      showBriefingQueued(mine.position, waiting.depth);
      if (generate) { generate.hidden = true; generate.disabled = true; }
      pollBriefingQueue();
    }
  } catch { /* Stay on the generate button when the queue cannot be read. */ }
}
document.addEventListener('visibilitychange', () => {
  if (document.hidden) clearTimeout(pollTimer);
  else { checkDay(); if (queuedRegeneration) pollRegenerationQueue(); else if (job) poll(); else if (queuedBriefing || queuedRecovery) pollBriefingQueue(); }
});
window.addEventListener('focus', checkDay);
document.addEventListener('website:language', () => {
  if (checkinDialogs.size) formSignature = '';  // Redraw check-in labels; its answers live in checkinStates.
  if (queuedRegeneration) pollRegenerationQueue(); else if (job) poll(); else if (queuedBriefing || queuedRecovery) pollBriefingQueue(); });
setInterval(checkDay, 60000);
checkDay(); resume();
