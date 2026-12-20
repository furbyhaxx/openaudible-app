// Page side of the authenticated media path. oa-media-sw.js adds the Authorization header to
// audio requests; this module holds the accounts it may use, in memory only, and answers the
// worker's questions. Nothing is written to storage, so a reload or sign-out forgets everything.

const READY_TIMEOUT_MS = 10000;
const CONTROL_TIMEOUT_MS = 3000;

const accounts = new Map();
let enabling = null;


function onMessage(event) {
  const data = event.data;
  if (event.source !== navigator.serviceWorker.controller || data?.type !== 'oa-media-auth' || !event.ports[0]) return;
  const account = accounts.get(data.url);
  event.ports[0].postMessage(account ? {authorization: `Bearer ${account.token}`, url: account.url} : null);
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

export function authorize(base, token, url) {
  for (const [id, account] of accounts) {
    if (account.base === base && account.token === token && account.url === url) return id;
  }
  const path = new URL(`/__oa_audio/${crypto.randomUUID()}`, location.origin).href;
  accounts.set(path, {base, token, url});
  return path;
}

export function revoke(base, token) {
  for (const [id, account] of accounts) {
    if (account.base === base && account.token === token) accounts.delete(id);
  }
}

/** Stops sending credentials to every server. */
export function revokeAll() {
  accounts.clear();
}
