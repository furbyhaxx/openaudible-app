// Page side of the authenticated media path. oa-media-sw.js adds the Authorization header to
// audio requests; this module holds the accounts it may use, in memory only, and answers the
// worker's questions. Nothing is written to storage, so a reload or sign-out forgets everything.

const READY_TIMEOUT_MS = 10000;
const CONTROL_TIMEOUT_MS = 3000;

const accounts = new Map();
let enabling = null;

function normalize(base) {
  const url = new URL(base);
  if (!url.pathname.endsWith('/')) url.pathname += '/';
  return url;
}

function authorizationFor(requestUrl) {
  let url;
  try {
    url = new URL(requestUrl);
  } catch {
    return null;
  }
  if (url.username || url.password) return null;
  for (const account of accounts.values()) {
    if (url.origin === account.origin && url.pathname.startsWith(`${account.pathname}api/`)) {
      return `Bearer ${account.token}`;
    }
  }
  return null;
}

function onMessage(event) {
  const data = event.data;
  if (!data || data.type !== 'oa-media-auth' || !event.ports[0]) return;
  const authorization = authorizationFor(data.url);
  event.ports[0].postMessage(authorization ? { authorization } : null);
}

function within(promise, ms, message) {
  let timer;
  const timeout = new Promise((_, reject) => {
    timer = setTimeout(() => reject(new Error(message)), ms);
  });
  return Promise.race([promise, timeout]).finally(() => clearTimeout(timer));
}

function controlled() {
  if (navigator.serviceWorker.controller) return Promise.resolve();
  return new Promise((resolve) => {
    navigator.serviceWorker.addEventListener('controllerchange', () => resolve(), { once: true });
  });
}

async function start(workerUrl) {
  if (!window.isSecureContext || !('serviceWorker' in navigator)) {
    throw new Error('Web playback needs a secure page (HTTPS or localhost) in a browser with service workers.');
  }
  navigator.serviceWorker.addEventListener('message', onMessage);
  await navigator.serviceWorker.register(new URL(workerUrl, document.baseURI), { updateViaCache: 'none' });
  await within(navigator.serviceWorker.ready, READY_TIMEOUT_MS, 'The media worker did not start. Serve oa-media-sw.js next to the app.');
  await within(controlled(), CONTROL_TIMEOUT_MS, 'The page is not controlled by the media worker. Reload without bypassing the cache.');
}

/** Registers the media worker once; resolves when it controls this page. */
export function enable(workerUrl) {
  if (!enabling) {
    enabling = start(workerUrl).catch((error) => {
      enabling = null;
      navigator.serviceWorker?.removeEventListener('message', onMessage);
      throw error;
    });
  }
  return enabling;
}

/** Whether the media worker controls this page right now. */
export function ready() {
  return Boolean(enabling && navigator.serviceWorker?.controller);
}

/** Lets the worker send `token` to the Audiobookshelf server at `base`. */
export function authorize(base, token) {
  const url = normalize(base);
  accounts.set(url.href, { origin: url.origin, pathname: url.pathname, token });
}

/** Stops sending credentials to the server at `base`. */
export function revoke(base) {
  accounts.delete(normalize(base).href);
}

/** Stops sending credentials to every server. */
export function revokeAll() {
  accounts.clear();
}
