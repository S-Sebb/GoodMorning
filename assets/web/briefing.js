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

function measureSections() {
  if (!sections.length) return;
  maxScroll = document.documentElement.scrollHeight - innerHeight;
  viewportHeight = innerHeight;
  positions = sections.map(section => ({ top: section.offsetTop, height: section.offsetHeight }));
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
  positions.forEach((position, index) => {
    if (position.top <= readingLine) current = index;
  });
  const atEnd = max <= 0 || window.scrollY >= max - 2;
  if (atEnd) current = positions.length - 1;
  if (current !== previousCurrent) {
    const mark = (node, active) => {
      if (!node) return;
      node.classList.toggle('active', active);
      if (active) node.setAttribute('aria-current', 'location');
      else node.removeAttribute('aria-current');
    };
    sections.forEach((section, index) => {
      const active = index === current;
      section.classList.toggle('is-current', active);
      mark(sectionList?.children[index], active);
    });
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
// Balanced columns (#426), placed once (#428): on wide screens the two columns end at about the same height. From the
// server's default, the shorter column shows more of its stories or task groups (marked data-fit), or else the taller
// one fewer. If that is not enough, the taller column's last sections (News, episodes, deals, stocks) move to a
// full-width band below the columns, or the Weather band becomes the top of the shorter column, whichever brings the
// bottoms closer. Every item stays in the page behind Show all or its group's own toggle.
// This happens once, while briefing.css holds the grid hidden, and then nothing moves: opening or closing something
// changes only its own section. Only a resize that changes the layout (one column and two, or bottoms that no longer
// fit) places the sections again, keeping what the reader opened or closed and what they are on. Narrow windows,
// phones and pages without JavaScript keep the server's layout and defaults.
const twoColumns = matchMedia('(min-width: 901px)');
const homes = new WeakMap();
const placed = new WeakSet();
const EVEN = 120;  // px: bottoms this close count as even, about one story or task group
const REFIT = 240;  // px: after a resize, bottoms further apart than this no longer fit the placement
let settled = false, placedWide = twoColumns.matches, placedWidth = innerWidth;
const fitShown = unit => unit.tagName === 'DETAILS' ? unit.open : !unit.hidden;
function fitSet(unit, show) {
  if (unit.tagName === 'DETAILS') unit.open = show; else unit.hidden = !show;
}
// The reader's choice, or what they are on, is never hidden or moved.
const held = node => node.matches('[data-fit-user]') || !!node.querySelector('[data-fit-user]') || node.contains(document.activeElement);
const free = root => [...root.querySelectorAll('[data-fit]')].filter(unit => !unit.closest('[data-fit-user]') && !unit.contains(document.activeElement));
const late = entry => entry.matches('.rank-5, .rank-6, :has(> .rank-5, > .rank-6)');
function even(columns) {
  const units = columns.map(free);
  for (const unit of units.flat()) fitSet(unit, unit.dataset.fitDefault === 'shown');
  const measure = () => {
    const [left, right] = columns.map(column => column.getBoundingClientRect().bottom);
    return [Math.abs(left - right), left > right ? 0 : 1];
  };
  let [gap, taller] = measure();
  while (gap > EVEN) {
    // Grow the shorter column first, else trim the taller; stop where one more step would overshoot and widen the gap.
    const grow = units[1 - taller].find(unit => !fitShown(unit)), step = grow ?? units[taller].findLast(fitShown);
    if (!step) break;
    fitSet(step, !!grow);
    const [after, side] = measure();
    if (after >= gap) { fitSet(step, !grow); break; }
    [gap, taller] = [after, side];
  }
  return [gap, taller];
}
// Move a section to the start of another part of the grid; keep it there only if the columns end closer together.
function attempt(columns, gap, entry, parent) {
  const [home, next] = [entry.parentElement, entry.nextElementSibling];
  homes.set(entry, [home, next]);
  parent.prepend(entry);
  const result = even(columns);
  if (result[0] < gap) return result;
  home.insertBefore(entry, next);
  homes.delete(entry);
  return null;
}
function placeColumns(grids) {
  for (const unit of document.querySelectorAll('[data-fit]:not([data-fit-default])')) unit.dataset.fitDefault = fitShown(unit) ? 'shown' : '';
  for (const grid of grids) {
    placed.add(grid);
    grid.classList.remove('glance-placed');
    const columns = [...grid.querySelectorAll(':scope > .glance-col')];
    const band = grid.querySelector(':scope > .glance-band:not(.glance-after)');
    let after = grid.querySelector(':scope > .glance-after');
    // Back to the server's layout first; the moves below are worked out afresh each time.
    for (const entry of [band && columns.map(column => column.firstElementChild).find(entry => homes.get(entry)?.[0] === band), ...(after?.children || [])]) {
      if (entry && !held(entry)) { const [home, next] = homes.get(entry); home.insertBefore(entry, next?.parentElement === home ? next : null); homes.delete(entry); }
    }
    for (const unit of free(grid)) fitSet(unit, unit.dataset.fitDefault === 'shown');
    if (!twoColumns.matches || columns.length !== 2) continue;
    let [gap, taller] = even(columns);
    while (gap > EVEN) {
      const column = columns[taller], last = column.lastElementChild;
      if (column.children.length < 2 || !late(last) || held(last)) break;
      if (!after) {
        after = document.createElement('div');
        after.className = 'glance-band glance-after';
        grid.append(after);
      }
      const result = attempt(columns, gap, last, after);
      if (!result) break;
      [gap, taller] = result;
    }
    const weather = band?.children.length === 1 && !after?.children.length && band.firstElementChild;
    if (gap > EVEN && weather && !held(weather)) attempt(columns, gap, weather, columns[1 - taller]);
    // Below the columns the stories have the full width: they show as many as without balancing.
    if (after) for (const unit of free(after)) fitSet(unit, unit.dataset.fitDefault === 'shown');
    grid.classList.add('glance-placed');
  }
  document.querySelectorAll('[data-news]').forEach(showNews);
  placedWide = twoColumns.matches;
  placedWidth = innerWidth;
}
// Placed once fonts are ready (or after 300 ms), then shown. Past the stylesheet's own one-second hold the reader
// already sees the server's layout, which then stays.
function settle() {
  if (settled) return;
  settled = true;
  const grids = [...document.querySelectorAll('.glance-grid')];
  if (!twoColumns.matches || grids.some(grid => grid.getAnimations().some(hold => hold.animationName === 'glance-hold'))) {
    const target = document.querySelector(':target'), top = target?.getBoundingClientRect().top;
    placeColumns(grids);
    if (target) scrollBy({top: target.getBoundingClientRect().top - top, behavior: 'instant'});
  } else for (const grid of grids) grid.classList.add('glance-placed');
  document.documentElement.classList.add('glance-settled');
  measureSections();
}
const allGap = () => Math.max(0, ...[...document.querySelectorAll('.glance-grid')].map(grid => {
  const [left, right] = [...grid.querySelectorAll(':scope > .glance-col')].map(column => column.getBoundingClientRect().bottom);
  return right === undefined ? 0 : Math.abs(left - right);
}));
// A resize places the sections again only once it has stopped and only when the layout changed: the window crossed
// between one and two columns, or the bottoms drifted too far apart. A phone's address bar changes only the height.
let resizeTimer = 0;
window.addEventListener('resize', () => {
  clearTimeout(resizeTimer);
  resizeTimer = setTimeout(() => {
    if (!settled || innerWidth === placedWidth) return;
    if (twoColumns.matches !== placedWide || (twoColumns.matches && allGap() > REFIT)) {
      placeColumns(document.querySelectorAll('.glance-grid'));
      measureSections();
    }
  }, 250);
});
// The reader's own Show all, Hide, filter, group or Summary toggle wins: their section is left as they set it. Every
// toggle opens or closes what is below it, so nothing above it moves and the page needs no scrolling; only the News
// Hide removes stories above its button and scrolls by exactly their height (newsFilters).
document.addEventListener('click', event => {
  event.target.closest('.glance-grid :is(summary, .filters button)')?.closest('.briefing-section')?.setAttribute('data-fit-user', '');
}, true);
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
    // The phone picker lists the sections in view order, each with its icon and saved title.
    sectionList.replaceChildren(...sections.map(section => {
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
  // A grid that arrives later (a briefing being prepared) is placed as it arrives, before it is drawn.
  if (settled) placeColumns([...document.querySelectorAll('.glance-grid')].filter(grid => !placed.has(grid)));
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
refreshBriefing();
// The app's News widget opens ?section=news: start at that kind of section, as its own anchor would.
const asked = new URLSearchParams(location.search).get('section');
const start = asked && sections.find(section => section.classList.contains(asked));
if (asked) history.replaceState(history.state, '', location.pathname + (start ? '#' + start.id : ''));
Promise.race([document.fonts?.ready, new Promise(done => setTimeout(done, 300))]).then(() => {
  settle();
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
// News: the first few stories, the same ones balancing left visible (not [hidden]), then Show all. Opening it shows
// the rest after them in the same order; its one button stays at the end and counts what Hide would hide. A category
// button shows that many of its own stories, the rest behind the same toggle. Without JavaScript the buttons stay
// hidden and Show all opens every story (briefing.css).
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
