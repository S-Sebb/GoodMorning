// Progressive enhancement: native anchors and all content work without JavaScript.
let sections = [];
const progress = document.querySelector('.reading-progress');
const backTop = document.querySelector('.back-to-top');
const sectionButton = document.querySelector('#mobile-sections');
const sectionDialog = document.querySelector('#mobile-section-dialog');
const sectionList = document.querySelector('#mobile-section-list');
const mobile = matchMedia('(max-width: 700px)');
// The app card shows only where the app can be downloaded and linked (the hosted site's Phones menu), until dismissed.
const appCardKey = 'goodmorningAppCardDismissed';
for (const card of document.querySelectorAll('.app-card')) {
  let dismissed = false;
  try { dismissed = localStorage.getItem(appCardKey) === '1'; } catch { /* Shown until dismissed this visit. */ }
  card.hidden = dismissed || !document.querySelector('#phones-menu');
  card.querySelector('.app-card-dismiss').addEventListener('click', () => {
    try { localStorage.setItem(appCardKey, '1'); } catch { /* Hidden for this visit. */ }
    document.querySelectorAll('.app-card').forEach(other => { other.hidden = true; });
  });
}
if (sectionButton) {
  sectionButton.addEventListener('click', () => {
    sectionDialog.showModal();
    document.documentElement.classList.add('section-picker-open');
    sectionButton.setAttribute('aria-expanded', 'true');
    sectionList.querySelector('[aria-current]')?.focus();
  });
  document.querySelector('#close-sections').addEventListener('click', () => sectionDialog.close());
  sectionDialog.addEventListener('close', () => {
    if (sectionDialog.open) return;
    document.documentElement.classList.remove('section-picker-open');
    sectionButton.setAttribute('aria-expanded', 'false');
  });
  sectionDialog.addEventListener('click', event => {
    const rect = sectionDialog.getBoundingClientRect();
    if (event.target === sectionDialog && (event.clientX < rect.left || event.clientX > rect.right
      || event.clientY < rect.top || event.clientY > rect.bottom)) sectionDialog.close();
  });
  // Phones have no floating Back to top button; the picker offers it instead.
  document.querySelector('#sections-top').addEventListener('click', () => sectionDialog.close());
  sectionList.addEventListener('click', event => {
    const link = event.target.closest('a');
    if (!link) return;
    sectionDialog.close();
    const target = document.querySelector(link.getAttribute('href'));
    target.tabIndex = -1;
    requestAnimationFrame(() => target.focus({preventScroll: true}));
  });
  mobile.addEventListener('change', () => { if (!mobile.matches && sectionDialog.open) sectionDialog.close(); });
}
backTop.hidden = false;
let scheduled = false;
let positions = [];
let maxScroll = 0;
let viewportHeight = innerHeight;
let previousCurrent = -1;
let topVisible = false;

function syncSectionPickerOrder() {
  if (!sectionList || !sections.length) return;
  const topById = new Map(sections.map((section, index) => [section.id, positions[index]?.top ?? section.offsetTop]));
  const links = [...sectionList.children];
  const ordered = [...links].sort((a, b) => {
    const idA = (a.getAttribute('href') || '').slice(1);
    const idB = (b.getAttribute('href') || '').slice(1);
    return (topById.get(idA) ?? 0) - (topById.get(idB) ?? 0);
  });
  if (ordered.some((link, index) => link !== links[index])) {
    const focused = sectionList.contains(document.activeElement) ? document.activeElement : null;
    for (const link of ordered) sectionList.append(link);
    focused?.focus({ preventScroll: true });
  }
}

function measureSections() {
  if (!sections.length) return;
  maxScroll = document.documentElement.scrollHeight - innerHeight;
  viewportHeight = innerHeight;
  positions = sections.map(section => ({ top: section.offsetTop, height: section.offsetHeight }));
  syncSectionPickerOrder();
  // Center in the actual content gutter, including wide screens and safe areas.
  const contentRight = sections[0].getBoundingClientRect().right;
  const safeRight = parseFloat(getComputedStyle(document.documentElement).getPropertyValue('--safe-right')) || 0;
  backTop.style.setProperty('--gutter-right', `${safeRight + (document.documentElement.clientWidth - safeRight - contentRight - backTop.offsetWidth) / 2}px`);
  previousCurrent = -1;
  updateReading();
}

function updateReading() {
  if (!sections.length || !positions.length) return;
  const y = window.scrollY;
  const max = maxScroll;
  progress.style.transform = `scaleX(${max > 0 ? Math.max(0, Math.min(1, y / max)) : 0})`;
  const readingLine = y + Math.min(viewportHeight * .3, 180);
  let current = 0;
  let bestTop = -Infinity;
  positions.forEach((position, index) => {
    if (position.top <= readingLine && position.top >= bestTop) {
      bestTop = position.top;
      current = index;
    }
  });
  const atEnd = max <= 0 || window.scrollY >= max - 2;
  if (atEnd) {
    let maxTop = -Infinity;
    positions.forEach((position, index) => {
      if (position.top >= maxTop) { maxTop = position.top; current = index; }
    });
  }
  if (current !== previousCurrent) {
    const mark = (node, active) => {
      if (!node) return;
      node.classList.toggle('active', active);
      if (active) node.setAttribute('aria-current', 'location');
      else node.removeAttribute('aria-current');
    };
    const activeHref = '#' + (sections[current]?.id || '');
    sections.forEach((section, index) => {
      section.classList.toggle('is-current', index === current);
    });
    if (sectionList) {
      for (const link of sectionList.children) {
        mark(link, link.getAttribute('href') === activeHref);
      }
    }
  }
  previousCurrent = current;
  const showBackTop = y > Math.min(viewportHeight * .45, 320);
  if (showBackTop !== topVisible) {
    backTop.classList.toggle('is-visible', showBackTop);
    backTop.setAttribute('aria-hidden', String(!showBackTop));
    topVisible = showBackTop;
  }
  if (!showBackTop && document.activeElement === backTop) {
    document.querySelector('.wordmark').focus({ preventScroll: true });
  }
  scheduled = false;
}
function scheduleReading() {
  if (!scheduled) { scheduled = true; requestAnimationFrame(updateReading); }
}
window.addEventListener('scroll', scheduleReading, { passive: true });
window.addEventListener('resize', measureSections);
const resizeObserver = 'ResizeObserver' in window ? new ResizeObserver(measureSections) : null;
let entryObserver;
const observedFrames = new WeakSet();
if ('IntersectionObserver' in window) {
  // Each section fades in once; replaying the fade on every re-entry repainted sections while scrolling back.
  entryObserver = new IntersectionObserver(entries => {
    for (const entry of entries.filter(entry => entry.isIntersecting)) {
      entry.target.firstElementChild.classList.add('arriving');
      entryObserver.unobserve(entry.target);
    }
  }, { rootMargin: '0px 0px -8% 0px' });
}
// Equal-Height Bento Bands (#455): band placement and row stretching are handled deterministically in HTML/CSS.
// Track explicit reader toggles (Show all, filters, task project accordions) so finishInPlace restores them.
document.addEventListener('click', event => {
  event.target.closest('.glance-grid :is(summary, .filters button)')?.closest('.briefing-section')?.setAttribute('data-fit-user', '');
}, true);
// When a Tasks card stretches to match a taller sibling column in a paired row, open collapsed project groups that fit
// inside the existing slack without increasing the row height.
function fillStretchedTasks() {
  if (!matchMedia('(min-width: 901px)').matches) return;
  for (const section of document.querySelectorAll('.glance-row .briefing-section.tasks:not([data-fit-user]):not([data-pending])')) {
    const row = section.closest('.glance-row');
    const body = section.querySelector(':scope > .section-body');
    if (!row || !body || !body.lastElementChild) continue;
    const rowHeight = row.getBoundingClientRect().height;
    for (const group of section.querySelectorAll('details.task-project:not([open])')) {
      const slack = section.getBoundingClientRect().bottom - body.lastElementChild.getBoundingClientRect().bottom;
      if (slack < 140) break;
      group.open = true;
      if (row.getBoundingClientRect().height > rowHeight + 2) {
        group.open = false;
        break;
      }
    }
  }
}
function refreshBriefing() {
  const previousSections = sections;
  markNext();
  newsFilters();
  // Each weather headline's one-line width in em, so briefing.css can shrink a long one to its tile.
  // A language switch changes the text, so this reruns.
  document.querySelectorAll('.weather-main').forEach(value => {
    value.style.width = 'max-content';
    value.style.setProperty('--value-ems', value.getBoundingClientRect().width / parseFloat(getComputedStyle(value).fontSize));
    value.style.width = '';
  });
  sections = Array.from(document.querySelectorAll('.briefing-section:not([hidden])'));
  let pickerFocus = null;
  if (sectionList) {
    const focusedLink = sectionDialog.open && sectionList.contains(document.activeElement)
      ? document.activeElement.closest('a')
      : null;
    if (focusedLink) {
      pickerFocus = {
        href: focusedLink.getAttribute('href') || '',
        label: focusedLink.querySelector('.nav-label')?.textContent.trim() || '',
      };
    }
    // The phone picker lists the sections in visual order, each with its icon and saved title.
    const visualSections = [...sections].sort((a, b) => a.offsetTop - b.offsetTop || a.offsetLeft - b.offsetLeft);
    sectionList.replaceChildren(...visualSections.map(section => {
      const link = document.createElement('a');
      link.href = '#' + section.id;
      const symbol = section.querySelector('.sec-icon');
      if (symbol) link.append(symbol.cloneNode(true));
      const label = section.querySelector('.section-name').cloneNode(true);
      label.className = 'nav-label';
      label.querySelectorAll('.visually-hidden').forEach(node => node.remove());
      link.append(label);
      return link;
    }));
    sectionButton.hidden = !sections.length;
    if (!sections.length && sectionDialog.open) sectionDialog.close();
  }
  resizeObserver?.disconnect();
  const questions = document.querySelector('#agent-questions');
  if (questions) resizeObserver?.observe(questions);
  previousSections.filter(section => !sections.includes(section)).forEach(section => entryObserver?.unobserve(section.parentElement));
  sections.forEach(section => {
    resizeObserver?.observe(section);
    let frame = section.parentElement;
    if (!frame.classList.contains('section-entry')) {
      frame = document.createElement('div');
      frame.className = 'section-entry';
      section.before(frame); frame.append(section);
    }
    if (!observedFrames.has(frame)) {
      if (section.hasAttribute('data-settled-section')) section.removeAttribute('data-settled-section');
      else entryObserver?.observe(frame);
      observedFrames.add(frame);
    }
  });
  fillStretchedTasks();
  measureSections();
  if (pickerFocus && sectionList && sectionDialog.open) {
    const links = [...sectionList.children];
    const restored = links.find(link => link.getAttribute('href') === pickerFocus.href)
      || (pickerFocus.label && links.find(link => (link.querySelector('.nav-label')?.textContent.trim() || '') === pickerFocus.label))
      || sectionList.querySelector('[aria-current]')
      || sectionList.firstElementChild;
    restored?.focus({ preventScroll: true });
  }
}
document.addEventListener('briefing:updated', refreshBriefing);
document.addEventListener('website:language', refreshBriefing);
document.addEventListener('secretary:timezone', event => {
  const zone = event.detail?.timezone;
  if (typeof zone === 'string' && zone && document.body.hasAttribute('data-zone')) {
    document.body.dataset.zone = zone;
    markNext();
  }
});
refreshBriefing();
// The app's News widget opens ?section=news: start at that kind of section, as its own anchor would.
const asked = new URLSearchParams(location.search).get('section');
const start = asked && sections.find(section => section.classList.contains(asked));
if (asked) history.replaceState(history.state, '', location.pathname + (start ? '#' + start.id : ''));
Promise.race([document.fonts?.ready, new Promise(done => setTimeout(done, 300))]).then(() => {
  fillStretchedTasks();
  measureSections();
  start?.scrollIntoView({behavior: 'instant'});
});
const days = document.querySelector('.briefing-letter .week-picker');
if (days && innerWidth <= 700) days.scrollLeft = days.scrollWidth;
// An offline copy (sw.js) names its date unless its edition is the account's current day, which ends at
// 04:00 in the account's timezone (briefing_day.py), wherever this device and its clock happen to be.
const offlineNotice = document.querySelector('.offline-notice');
if (offlineNotice) {
  const now = Object.fromEntries(new Intl.DateTimeFormat('en', {timeZone: offlineNotice.dataset.zone, year: 'numeric',
    month: 'numeric', day: 'numeric', hour: 'numeric', hourCycle: 'h23'}).formatToParts(new Date()).map(part => [part.type, Number(part.value)]));
  const today = new Date(Date.UTC(now.year, now.month - 1, now.day - (now.hour < 4))).toISOString().slice(0, 10);
  const shown = ('unreachable' in offlineNotice.dataset ? 'unreachable' : 'offline') + (offlineNotice.dataset.day === today ? '-today' : '-earlier');
  for (const line of offlineNotice.querySelectorAll('span')) line.hidden = line.className !== shown;
}
// The account's local date and time as "YYYY-MM-DDTHH:MM" in `zone`, or this device's when the page has none.
function localNow(zone) {
  const parts = Object.fromEntries(new Intl.DateTimeFormat('en', {timeZone: zone || undefined, year: 'numeric', month: '2-digit',
    day: '2-digit', hour: '2-digit', minute: '2-digit', hourCycle: 'h23'}).formatToParts(new Date()).map(part => [part.type, part.value]));
  return `${parts.year}-${parts.month}-${parts.day}T${parts.hour}:${parts.minute}`;
}
// The morning timeline marks the next event still to come today, in the account's timezone. Streamed sections
// arrive later, so refreshBriefing reruns this and the News filters; both are idempotent.
function markNext() {
  if (document.documentElement.dataset.edition !== 'gm') return;
  const now = localNow(document.body.dataset.zone);
  const events = [...document.querySelectorAll('.timeline .ev[data-start]')];
  const next = events.find(event => event.dataset.start.slice(0, 10) === now.slice(0, 10) && event.dataset.start >= now);
  for (const event of events) {
    event.classList.toggle('next', event === next);
    const badge = event.querySelector('.badge.next');
    if (badge) badge.hidden = event !== next;
  }
}
// News: the server's initial preview (not [hidden]), then Show all. Opening it shows the rest after them in the same
// order; its one button stays at the end and counts what Hide would hide. A category button shows that many of its own
// stories, the rest behind the same toggle. Without JavaScript the buttons stay hidden and Show all opens every story.
function uiText(node, text) {
  node.dataset.uiText = text;
  node.textContent = typeof goodmorningT === 'function' ? goodmorningT(text) : text;
}
function showNews(news) {
  const library = news.querySelector(':scope > .news-all');
  if (!library) return;
  const stories = [...news.querySelectorAll(':scope > .news-preview > .story')];
  const group = news.querySelector('.filters [aria-pressed="true"]')?.dataset.group ?? '';
  const mine = group === '' ? stories : stories.filter(story => story.dataset.group === group);
  const first = Math.min(stories.filter(story => !story.hidden).length, mine.length);
  const inView = new Set(mine.slice(0, library.open ? mine.length : first));
  news.classList.toggle('filtered', group !== '');
  for (const story of stories) story.classList.toggle('in-view', inView.has(story));
  news.classList.toggle('complete', first === mine.length);
  uiText(library.querySelector('.when-closed bdi'), `Show all ${mine.length} stories`);
  uiText(library.querySelector('.when-open bdi'), `Hide ${mine.length - first} stories`);
  library.querySelector('summary').setAttribute('aria-expanded', String(library.open));
}
function newsFilters() {
  for (const library of document.querySelectorAll('.news-all:not([data-ready])')) {
    library.dataset.ready = 'true';
    const news = library.parentElement, summary = library.querySelector('summary');
    summary.addEventListener('click', event => {
      event.preventDefault();
      const top = summary.getBoundingClientRect().top;
      library.open = !library.open;
      showNews(news);
      // Hide takes away stories above the button: scroll up by their height, so the button stays under the pointer
      // and the first few stories end at it. Near the top the browser stops at the page start.
      if (!library.open) scrollBy({top: summary.getBoundingClientRect().top - top, behavior: 'instant'});
      summary.focus({preventScroll: true});
    });
    showNews(news);
  }
  for (const news of document.querySelectorAll('[data-news]')) {
    const filters = news.querySelector('.filters');
    if (!filters || filters.dataset.ready) continue;
    filters.dataset.ready = 'true';
    filters.hidden = false;
    filters.addEventListener('click', event => {
      const button = event.target.closest('button');
      if (!button) return;
      for (const other of filters.children) other.setAttribute('aria-pressed', String(other === button));
      showNews(news);
    });
  }
}
