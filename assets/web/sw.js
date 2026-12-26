// Shows notifications, and keeps the account's latest morning and evening briefings for reading offline.
// The copies live in one cache named after the account's owner tag (briefing_gateway.py), which is deleted
// as soon as the site answers for nobody, or for another account; auth.js also deletes it at sign-out.
const COPIES = ['/offline/gm', '/offline/gn'];
const PREFIX = 'offline-';
const RUNE_CACHE = 'rune-app-v1';
const RUNE_IMMUTABLE_RE = /^\/rune-app\/([0-9a-f]{16})\/.+$/;
const RUNE_MAX_HASHES = 2;
const recentRuneHashes = [];
let runePruneQueue = Promise.resolve();
let refreshing = null;
let again = false;
let quiet = null;
// Raised whenever the copies are forgotten, so a refresh already under way never writes them back.
let generation = 0;

self.addEventListener('install', () => self.skipWaiting());
// The page that registered this worker already loaded, so the first copies are fetched now.
self.addEventListener('activate', event => event.waitUntil(Promise.all([self.clients.claim(), update()])));
// Finishing a briefing in place does not navigate, so browser.js asks for an offline refresh here.
self.addEventListener('message', event => {
  if (event.data?.type === 'refresh-offline') event.waitUntil(updateWhenQuiet());
});

self.addEventListener('fetch', event => {
  const request = event.request;
  const url = new URL(request.url);
  if (request.method !== 'GET' || url.origin !== self.location.origin) return;
  const runeMatch = RUNE_IMMUTABLE_RE.exec(url.pathname);
  if (runeMatch) {
    event.respondWith(runeAsset(request, runeMatch[1], event));
    return;
  }
  if (request.mode === 'navigate') {
    event.respondWith(fetch(request).then(response => {
      if (failed(response)) return offline(request, response);
      // The sign-in page means nobody is signed in here; the password page may mean a password change is due.
      // Neither waits, so a connection lost right after never leaves the copies behind.
      const path = url.pathname;
      event.waitUntil(response.ok && path === '/login' ? forgetAll() : response.ok && path === '/password' ? update() : updateWhenQuiet());
      return response;
    }, () => offline(request)));
  } else if (['style', 'script', 'font', 'image'].includes(request.destination)) {
    // Online, everything comes from the network as before; offline, the copies' own files come from the cache.
    const keptFile = async otherwise => await (await kept())?.match(request, {ignoreVary: true}) || otherwise;
    event.respondWith(fetch(request).then(response => failed(response) ? keptFile(response) : response, () => keptFile(Response.error())));
  }
});

// Cache-first immutable storage for content-hashed `/rune-app/<16-hex-hash>/*` assets.
// Retains at most the 2 most recently observed hashes via a serialized prune queue so a late
// response from an older open tab never evicts a newer active bundle, while all Cache Storage
// failures gracefully fall through to live network fetches.
function rememberRuneHash(hash) {
  if (recentRuneHashes.includes(hash)) return false;
  recentRuneHashes.push(hash);
  while (recentRuneHashes.length > RUNE_MAX_HASHES) recentRuneHashes.shift();
  return true;
}

function scheduleRunePrune(cache) {
  const keep = new Set(recentRuneHashes);
  runePruneQueue = runePruneQueue
    .then(async () => {
      try {
        for (const entry of await cache.keys()) {
          const match = RUNE_IMMUTABLE_RE.exec(new URL(entry.url).pathname);
          if (!match || !keep.has(match[1])) await cache.delete(entry);
        }
      } catch {
        // Cache Storage failure must never break asset loading or worker stability.
      }
    })
    .catch(() => {});
  return runePruneQueue;
}

async function runeAsset(request, hash, event) {
  let cache = null;
  try {
    cache = await caches.open(RUNE_CACHE);
    const hit = await cache.match(request, {ignoreVary: true});
    if (hit) {
      if (rememberRuneHash(hash)) event.waitUntil(scheduleRunePrune(cache));
      return hit;
    }
  } catch {
    cache = null;
  }
  const response = await fetch(request);
  const finalPath = response.url ? new URL(response.url).pathname : '';
  if (
    cache &&
    response.status === 200 &&
    response.type === 'basic' &&
    !response.redirected &&
    finalPath === new URL(request.url).pathname &&
    (response.headers.get('Cache-Control') || '').includes('immutable')
  ) {
    const copy = response.clone();
    event.waitUntil((async () => {
      try {
        await cache.put(request, copy);
        if (rememberRuneHash(hash)) await scheduleRunePrune(cache);
      } catch {
        // Ignore quota / private-mode / corrupt Cache Storage write errors.
      }
    })());
  }
  return response;
}

// NGINX in front of a stopped gateway, a deployment pause or an unavailable secretary: the server, not the connection.
function failed(response) {
  return [502, 503, 504].includes(response.status);
}

// A refresh asked for while one runs follows it once, so the newest page load always gets its own check.
function update() {
  if (refreshing) {
    again = true;
    return refreshing;
  }
  refreshing = (async () => {
    do {
      again = false;
      await refresh().catch(() => {});
    } while (again);
  })().finally(() => { refreshing = null; });
  return refreshing;
}

// The refresh renders both copies on the server, so it waits until the new page has loaded its own files
// and no other page was opened meanwhile; quick switches refresh once, after the last one.
function updateWhenQuiet() {
  if (quiet) clearTimeout(quiet.timer);
  else {
    let done;
    quiet = {settled: new Promise(resolve => { done = resolve; })};
    quiet.done = done;
  }
  const waiting = quiet;
  waiting.timer = setTimeout(() => { quiet = null; update().then(waiting.done); }, 3000);
  return waiting.settled;
}

async function kept() {
  const name = (await caches.keys()).find(key => key.startsWith(PREFIX));
  return name && caches.open(name);
}

function forgetAll() {
  generation++;
  return forget();
}

async function forget(except) {
  for (const name of await caches.keys()) if (name.startsWith(PREFIX) && name !== except) await caches.delete(name);
}

// Briefing pages open their own edition; any other page opens the morning from 04:00 until 17:00 in the account's
// timezone, which the copies name (briefing_server.py), then the evening, or whichever is kept. A copy shown instead of
// the server's error page says the server failed (briefing.js); with no copy that error page stays.
async function offline(request, failure) {
  const cache = await kept();
  const copies = cache ? await Promise.all(COPIES.map(path => cache.match(path, {ignoreVary: true}))) : [];
  if (!copies.some(Boolean)) return failure || Response.error();
  const texts = await Promise.all(copies.map(copy => copy?.text()));
  const zone = texts.join('').match(/data-zone="([^"]+)"/)?.[1];
  const hour = Number(new Intl.DateTimeFormat('en', {timeZone: zone, hour: 'numeric', hourCycle: 'h23'}).format());
  const wanted = (new URL(request.url).pathname.match(/\/(gm|gn)(?:\.html)?$/) || [])[1] || (hour >= 4 && hour < 17 ? 'gm' : 'gn');
  const shown = (wanted === 'gm' ? [0, 1] : [1, 0]).find(index => copies[index]);
  const headers = new Headers(copies[shown].headers);
  headers.delete('Content-Length');
  const text = texts[shown];
  return new Response(failure ? text.replace('class="offline-notice"', 'class="offline-notice" data-unreachable') : text, {headers});
}

async function refresh() {
  const started = generation;
  const stale = () => generation !== started;
  let cache = await kept();
  for (const path of COPIES) {
    const copy = cache && await cache.match(path, {ignoreVary: true});
    const response = await fetch(path, {cache: 'no-store', redirect: 'manual', headers: copy ? {'If-None-Match': copy.headers.get('ETag')} : {}});
    // A redirect to sign-in or the password page, or a refusal: nobody this device may keep a copy for.
    if (response.type === 'opaqueredirect' || response.status === 401 || response.status === 403) return forgetAll();
    const owner = response.headers.get('X-GoodMorning-Owner');
    if (!owner || stale()) return;  // Maintenance or an outage: keep what this device has.
    await forget(PREFIX + owner);
    cache = await caches.open(PREFIX + owner);
    if (response.status === 200) await cache.put(path, response);
    else if (response.status === 404) await cache.delete(path);  // No saved edition this week.
  }
  if (cache && !stale()) await keepFiles(cache, stale);
}

// Keeps exactly the stylesheets, scripts, icons and images the copies name, and the fonts and pictures
// those stylesheets name.
async function keepFiles(cache, stale) {
  const files = new Set();
  const add = async () => {
    for (const file of files) if (!stale() && !await cache.match(file, {ignoreVary: true})) await cache.add(file).catch(() => {});
  };
  for (const path of COPIES) {
    const copy = await cache.match(path, {ignoreVary: true});
    if (copy) for (const [, file] of (await copy.text()).matchAll(/<(?:link|script|img)\b[^>]*?\s(?:href|src)="(\/[^"/][^"]*)"/g)) files.add(file);
  }
  await add();
  for (const file of [...files]) {
    const sheet = new URL(file, self.location.origin).pathname.endsWith('.css') && await cache.match(file, {ignoreVary: true});
    if (sheet) for (const [, name] of (await sheet.text()).matchAll(/url\(["']?([^"')]+)/g)) {
      const url = new URL(name, self.location.origin + file);
      if (url.origin === self.location.origin) files.add(url.pathname + url.search);
    }
  }
  for (const request of await cache.keys()) {
    const url = new URL(request.url);
    if (!COPIES.includes(url.pathname) && !files.has(url.pathname + url.search)) await cache.delete(request);
  }
  await add();
}

self.addEventListener('push', event => {
  const message = event.data.json();
  event.waitUntil((async () => {
    // Status updates are already on screen while GoodMorning is in front; reminders always show.
    if (!['events', 'gm', 'gn'].includes(message.kind)) {
      const windows = await clients.matchAll({type: 'window', includeUncontrolled: true});
      if (windows.some(window => window.focused && window.visibilityState === 'visible')) return;
    }
    await self.registration.showNotification(message.title, {
      body: message.body, tag: message.tag, data: {url: message.url}, icon: '/icons/app-192.png'
    });
  })());
});

self.addEventListener('notificationclick', event => {
  event.notification.close();
  const url = new URL(event.notification.data.url, self.location.origin);
  if (url.origin !== self.location.origin) return;
  event.waitUntil((async () => {
    // navigate() works only on pages this worker controls, and a click allows a single
    // focus() or openWindow(), so navigate first and spend the click on focus last.
    const open = (await clients.matchAll({type: 'window'})).find(window => 'navigate' in window);
    if (!open) return clients.openWindow(url.href);
    const navigated = await open.navigate(url.href);
    return (navigated || open).focus();
  })());
});
