// Inside the installed app only (Chrome's app view or the app's own WebView), remember this page
// so the next launch reopens it.
const goodmorningInApp = matchMedia('(display-mode: standalone)').matches || navigator.userAgent.includes('GoodMorningApp/');
if (goodmorningInApp) {
  document.cookie = 'GoodMorningAppPage=' + encodeURIComponent(location.pathname) + '; Path=/; Secure; SameSite=Strict; Max-Age=31536000';
}

// The service worker keeps this account's latest briefings for reading offline, also in the app's WebView.
if ('serviceWorker' in navigator) navigator.serviceWorker.register('/sw.js').catch(() => {});

// Notifications belong to each device: a browser through Web Push, a phone without it through the
// linked GoodMorning app.
let goodmorningBeforeSignOut;
(() => {
  const form = document.querySelector('#notification-form');
  const others = document.querySelector('#notification-devices');
  if (!form) return;
  const t = (key, values) => typeof goodmorningT === 'function' ? goodmorningT(key, values) : key;
  const pushable = 'serviceWorker' in navigator && 'PushManager' in window && 'Notification' in window;
  // The app's own WebView has no Web Push; once linked, the app posts notifications itself and names its link.
  const inApp = navigator.userAgent.includes('GoodMorningApp/');
  const ownLink = (navigator.userAgent.match(/GoodMorningLink\/([a-f0-9]{16})/) || [])[1];
  const csrf = JSON.parse(document.querySelector('#language-config').dataset.config).csrf;
  const status = form.querySelector('#notification-status');
  const device = form.querySelector('#notification-device');
  const choices = form.querySelector('#notification-choices');
  const feedback = form.querySelector('#notification-feedback');
  const lead = form.querySelector('#notification-lead');
  const kinds = ['briefing', 'waiting', 'chat', 'events', 'gm', 'gn'];
  const times = ['gm_time', 'gn_time'];
  let state = {devices: [], links: []};
  let here = null;  // {device: id} or {link: id} while this device gets notifications.

  const post = async (path, body) => {
    const response = await fetch(path, {method: 'POST', credentials: 'same-origin', cache: 'no-store',
      headers: {'Content-Type': 'application/json', 'X-Briefing-CSRF': csrf}, body: JSON.stringify(body)});
    const value = await goodmorningJSON(response);
    if (!response.ok) throw new Error(value.error || t('Notification settings could not be saved. Try again.'));
    return value;
  };
  const load = async () => {
    const response = await fetch('/api/push', {credentials: 'same-origin', cache: 'no-store'});
    const value = await goodmorningJSON(response);
    if (!response.ok) throw new Error(value.error);
    state = value;
  };
  const current = async () => {
    const registration = await navigator.serviceWorker.getRegistration('/');
    return registration && await registration.pushManager.getSubscription();
  };
  const key = () => Uint8Array.from(atob(state.publicKey.replace(/-/g, '+').replace(/_/g, '/')), c => c.charCodeAt(0));
  // The server names a subscription by the start of its endpoint's SHA-256, so the endpoint stays private.
  const deviceName = async endpoint => [...new Uint8Array(await crypto.subtle.digest('SHA-256', new TextEncoder().encode(endpoint)))]
    .map(byte => byte.toString(16).padStart(2, '0')).join('').slice(0, 16);
  const browserName = () => {
    const agent = navigator.userAgent;
    const browser = /Edg\//.test(agent) ? 'Edge' : /Firefox\//.test(agent) ? 'Firefox' : /Chrome\//.test(agent) ? 'Chrome' : /Safari\//.test(agent) ? 'Safari' : 'Browser';
    const system = /Android/.test(agent) ? 'Android' : /iPhone|iPad/.test(agent) ? 'iOS' : /Windows/.test(agent) ? 'Windows'
      : /Mac OS/.test(agent) ? 'macOS' : /CrOS/.test(agent) ? 'ChromeOS' : /Linux/.test(agent) ? 'Linux' : '';
    const name = matchMedia('(display-mode: standalone)').matches ? 'GoodMorning app' : browser;
    return system ? t('{name} on {system}', {name, system}) : name;
  };
  const settingsOf = place => (place.device ? state.devices.find(item => item.id === place.device)
    : state.links.find(item => item.id === place.link)).settings;

  async function locate() {
    if (!pushable) return ownLink && state.links.some(item => item.id === ownLink) ? {link: ownLink} : null;
    const subscription = await current();
    if (!subscription) return null;
    const name = await deviceName(subscription.endpoint);
    const known = state.devices.find(item => item.id === name);
    // Older Android apps open the site in Chrome. Subscribing again names their linked phone, so the
    // server can drop this subscription once the updated app posts notifications itself.
    if (known && !known.linked && goodmorningInApp) {
      post('/api/push/subscribe', {subscription: subscription.toJSON(), label: known.label}).catch(() => {});
    }
    return known ? {device: name} : null;
  }

  async function show() {
    here = await locate();
    choices.hidden = !here;
    if (here) {
      const chosen = settingsOf(here);
      kinds.forEach(name => { form.elements[name].checked = chosen[name]; });
      times.forEach(name => { form.elements[name].value = chosen[name]; });
      lead.value = String(chosen.lead);
      timesFollowSwitches();
    }
    if (!pushable) {
      device.hidden = true;
      status.textContent = here ? t('This phone gets notifications from the GoodMorning app. They usually arrive within a few minutes, or later while the phone is saving battery.')
        : t('Link this phone in Phones → Linked phones to get notifications here.');
    } else {
      const blocked = Notification.permission === 'denied';
      // Blocked choices stay visible but disabled, so it is clear what unblocking brings back.
      device.hidden = choices.disabled = blocked;
      status.classList.toggle('notification-warning', blocked);
      status.textContent = blocked
        ? t('Notifications are blocked for this site, so this device can’t get them. To allow them, open the site settings from the icon beside the web address, or turn on notifications for this app in your phone’s settings.')
        : t(here ? 'Notifications are on for this device.' : 'Notifications are off for this device.');
      device.textContent = t(here ? 'Turn off for this device' : 'Turn on for this device');
    }
    showOthers();
  }

  // Account lists every device that gets notifications, so a lost or unused one can be stopped.
  function showOthers() {
    if (!others) return;
    const list = others.querySelector('#notification-device-list');
    const items = [
      ...state.devices.map(item => ({...item, place: {device: item.id}})),
      ...state.links.filter(item => item.notifies && kinds.some(name => item.settings[name])).map(item => ({...item, place: {link: item.id}}))];
    list.replaceChildren(...items.map(item => {
      const row = document.createElement('li');
      const name = document.createElement('span');
      const mine = here && (here.device || here.link) === item.id;
      name.textContent = mine ? t('{name} (this device)', {name: item.label}) : item.label;
      if (item.created) {
        const when = document.createElement('small');
        when.textContent = t('Added {date}', {date: new Date(item.created * 1000).toLocaleDateString()});
        name.append(when);
      }
      const off = document.createElement('button');
      off.type = 'button';
      off.textContent = t('Turn off');
      off.addEventListener('click', async () => {
        off.disabled = true;
        try {
          if (mine && item.place.device) await turnOff();
          else if (item.place.device) await post('/api/push/unsubscribe', item.place);
          else await post('/api/push/settings', {...item.place, settings: {...item.settings, ...Object.fromEntries(kinds.map(kind => [kind, false]))}});
          await load(); await show();
          others.querySelector('#notification-devices-feedback').textContent = t('Notifications turned off for {name}.', {name: item.label});
        } catch (error) { others.querySelector('#notification-devices-feedback').textContent = error.message; off.disabled = false; }
      });
      row.append(name, off);
      return row;
    }));
    others.hidden = !items.length;
  }

  async function turnOn() {
    if (await Notification.requestPermission() !== 'granted') return;
    const registration = await navigator.serviceWorker.register('/sw.js');
    try {
      await navigator.serviceWorker.ready;
      const subscription = await registration.pushManager.subscribe({userVisibleOnly: true, applicationServerKey: key()});
      await post('/api/push/subscribe', {subscription: subscription.toJSON(), label: browserName()});
    } catch (error) {
      await turnOff().catch(() => {});  // Leave nothing half set up.
      throw error;
    }
  }

  async function turnOff() {
    const subscription = await current();
    if (subscription) {
      await post('/api/push/unsubscribe', {endpoint: subscription.endpoint});
      await subscription.unsubscribe();
    }
  }

  device.addEventListener('click', async () => {
    device.disabled = true; feedback.textContent = '';
    const on = Boolean(here);
    try { await (on ? turnOff() : turnOn()); }
    catch { feedback.textContent = t(on ? 'Notifications could not be turned off. Try again.' : 'Notifications could not be turned on for this device. Try again later.'); }
    finally { device.disabled = false; await load().catch(() => {}); await show(); }
  });

  // A reminder that is off keeps its time for when it is turned back on.
  const timesFollowSwitches = () => times.forEach(name => { form.elements[name].disabled = !form.elements[name.replace('_time', '')].checked; });

  form.addEventListener('change', async () => {
    if (!here) return;
    timesFollowSwitches();
    if (times.some(name => !form.elements[name].value)) return;  // Wait until the time is complete.
    const settings = Object.fromEntries(kinds.map(name => [name, form.elements[name].checked]));
    times.forEach(name => { settings[name] = form.elements[name].value; });
    settings.lead = Number(lead.value);
    feedback.textContent = '';
    try { await post('/api/push/settings', {...here, settings}); feedback.textContent = t('Notification settings saved.'); await load(); showOthers(); }
    catch (error) { feedback.textContent = error.message; }
  });

  goodmorningBeforeSignOut = async () => {
    if (!pushable) return;
    try { await turnOff(); } catch { /* Signing out must still work offline. */ }
  };

  // Linking or unlinking a phone changes which phones can get notifications.
  document.addEventListener('goodmorning:phones', async () => { try { await load(); await show(); } catch { /* Keep what is shown. */ } });

  (async () => {
    try {
      await load();
      await show();
      // Allowing or blocking notifications in the browser updates the pop-up without a reload.
      if (pushable) navigator.permissions?.query({name: 'notifications'})
        .then(permission => permission.addEventListener('change', () => show().catch(() => {}))).catch(() => {});
      // Notifications show only where they can work.
      if (pushable || inApp) form.hidden = false;
    } catch { /* Without the server's answer the sections stay hidden. */ }
  })();
})();

// Widget theme: shown only in the linked app, for that phone's widgets, which pick it up when the app syncs.
(() => {
  const form = document.querySelector('#widget-theme-form');
  const ownLink = (navigator.userAgent.match(/GoodMorningLink\/([a-f0-9]{16})/) || [])[1];
  if (!form || !ownLink) return;
  const t = key => typeof goodmorningT === 'function' ? goodmorningT(key) : key;
  const csrf = JSON.parse(document.querySelector('#language-config').dataset.config).csrf;
  const select = form.querySelector('#widget-theme');
  const feedback = form.querySelector('#widget-theme-feedback');
  let saved;
  select.addEventListener('change', async () => {
    select.disabled = true;
    try {
      const response = await fetch('/api/app/widgets', {method: 'POST', credentials: 'same-origin', cache: 'no-store',
        headers: {'Content-Type': 'application/json', 'X-Briefing-CSRF': csrf}, body: JSON.stringify({link: ownLink, theme: select.value})});
      const value = await goodmorningJSON(response);
      if (!response.ok) throw new Error(value.error || t('Widget theme could not be saved. Try again.'));
      saved = value.theme;
      feedback.textContent = t('Widget theme saved. Widgets change when you leave the app.');
    } catch (error) { select.value = saved; feedback.textContent = error.message; }
    finally { select.disabled = false; }
  });
  (async () => {
    try {
      const response = await fetch('/api/app/links', {credentials: 'same-origin', cache: 'no-store'});
      const link = response.ok && (await goodmorningJSON(response)).links.find(item => item.id === ownLink);
      if (!link) return;
      select.value = saved = link.widgets;
      form.hidden = false;
    } catch { /* Without the server's answer the section stays hidden. */ }
  })();
})();

// Linked phones: the owner types (or pastes) the code the Android app shows, or the app opens this
// page with it filled in; linked phones can be removed.
(() => {
  const form = document.querySelector('#app-link-form');
  if (!form) return;
  const t = (key, values) => typeof goodmorningT === 'function' ? goodmorningT(key, values) : key;
  const csrf = JSON.parse(document.querySelector('#language-config').dataset.config).csrf;
  const list = form.querySelector('#app-links');
  const feedback = form.querySelector('#app-link-feedback');
  const code = form.querySelector('#app-link-code');
  const post = async (path, body) => {
    const response = await fetch(path, {method: 'POST', credentials: 'same-origin', cache: 'no-store',
      headers: {'Content-Type': 'application/json', 'X-Briefing-CSRF': csrf}, body: JSON.stringify(body)});
    const value = await goodmorningJSON(response);
    if (!response.ok) throw new Error(value.error || t('Phone request could not be read. Update the app or try again.'));
    return value;
  };
  // ABCD-2345: letters and digits only, the dash added after the first four.
  const format = (value, typing) => {
    const raw = value.toUpperCase().replace(/[^A-Z0-9]/g, '').slice(0, 8);
    return raw.length > 4 || (raw.length === 4 && typing) ? raw.slice(0, 4) + '-' + raw.slice(4) : raw;
  };
  code.addEventListener('input', event => { code.value = format(code.value, !event.inputType?.startsWith('delete')); });
  function show(links) {
    list.replaceChildren(...links.map(link => {
      const item = document.createElement('li');
      const name = document.createElement('span');
      name.textContent = link.label;
      const when = document.createElement('small');
      when.textContent = t('Linked {date}', {date: new Date(link.created * 1000).toLocaleDateString()});
      name.append(when);
      const remove = document.createElement('button');
      remove.type = 'button';
      remove.textContent = t('Unlink');
      remove.addEventListener('click', async () => {
        remove.disabled = true;
        try {
          show((await post('/api/app/unlink', {id: link.id})).links);
          feedback.textContent = t('Phone unlinked. Its widgets stop updating.');
          document.dispatchEvent(new Event('goodmorning:phones'));
        } catch (error) { feedback.textContent = error.message; remove.disabled = false; }
      });
      item.append(name, remove);
      return item;
    }));
  }
  form.addEventListener('submit', async event => {
    event.preventDefault();
    const button = form.querySelector('button[type="submit"]');
    button.disabled = true; feedback.textContent = '';
    let linkedCount = null;
    try {
      const value = await post('/api/app/link', {code: code.value});
      show(value.links); code.value = '';
      feedback.textContent = t('{name} is linked. Its widgets update within a minute.', {name: value.label});
      linkedCount = value.links.length;
    } catch (error) { feedback.textContent = error.message; }
    finally { button.disabled = false; }
    if (linkedCount === null) return;
    // The phone collects its token a few seconds later; then it appears in the list.
    (async () => {
      try {
        for (let attempt = 0; attempt < 10; attempt++) {
          await new Promise(resolve => setTimeout(resolve, 3000));
          const response = await fetch('/api/app/links', {credentials: 'same-origin', cache: 'no-store'});
          const links = response.ok ? (await goodmorningJSON(response)).links : [];
          if (links.length > linkedCount) { show(links); document.dispatchEvent(new Event('goodmorning:phones')); break; }
        }
      } catch { /* Follow-up refresh is best-effort. */ }
    })();
  });
  (async () => {
    try {
      const response = await fetch('/api/app/links', {credentials: 'same-origin', cache: 'no-store'});
      if (!response.ok) return;
      show((await goodmorningJSON(response)).links);
      form.hidden = false;
      // The app's "Link in GoodMorning" opens a page with ?link=CODE: fill it in for the owner to confirm.
      const address = new URL(location.href);
      const offered = address.searchParams.get('link');
      if (offered) {
        address.searchParams.delete('link');
        history.replaceState(history.state, '', address.pathname + address.search + address.hash);
        code.value = format(offered, false);
        const menu = form.closest('details.menu');
        if (menu) menu.open = true;
        form.scrollIntoView({block: 'center'});
        form.querySelector('button[type="submit"]').focus({preventScroll: true});
        feedback.textContent = t('Check that this code matches the app, then tap Link phone.');
      }
    } catch { /* Without the server's answer the section stays hidden. */ }
  })();
})();
