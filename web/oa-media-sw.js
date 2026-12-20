// Adds the Audiobookshelf account to audio requests made by the page's <audio> element.
// Media elements cannot send an Authorization header, and the account must not travel in the
// URL. The worker keeps no credentials: for every request it asks the page that made it, and
// the page answers only for the servers the signed-in accounts belong to.
'use strict';

const ASK_TIMEOUT_MS = 5000;

const shell = self.OA_SHELL;
self.addEventListener('install', event => event.waitUntil((async () => {
  if (shell) await (await caches.open(shell.id)).addAll(shell.paths);
  await self.skipWaiting();
})()));
self.addEventListener('activate', event => event.waitUntil((async () => {
  if (shell) for (const id of await caches.keys()) {
    if (id.startsWith('oa-shell-') && id !== shell.id) await caches.delete(id);
  }
  await self.clients.claim();
})()));

self.addEventListener('fetch', (event) => {
  const request = event.request;
  if (request.method !== 'GET') return;
  const url = new URL(request.url);
  if (url.origin !== location.origin) return;
  if (shell && !url.search && shell.paths.includes(url.pathname)) {
    event.respondWith(caches.open(shell.id).then(async cache => await cache.match(request) ?? fetch(request)));
  } else if (request.destination === 'audio' && url.pathname.startsWith('/__oa_audio/')) {
    event.respondWith(authorized(event));
  }
});

async function owners(event) {
  if (event.clientId) {
    const client = await self.clients.get(event.clientId);
    if (client) return [client];
  }
  return [];
}

function ask(client, url) {
  return new Promise((resolve) => {
    const channel = new MessageChannel();
    const timer = setTimeout(() => resolve(null), ASK_TIMEOUT_MS);
    channel.port1.onmessage = (message) => {
      clearTimeout(timer);
      resolve(message.data);
    };
    client.postMessage({ type: 'oa-media-auth', url }, [channel.port2]);
  });
}

async function authorized(event) {
  const request = event.request;
  let reply = null;
  for (const client of await owners(event)) {
    reply = await ask(client, request.url);
    if (reply) break;
  }
  if (!reply || typeof reply.authorization !== 'string') {
    return new Response(null, {status: 401});
  }
  const headers = new Headers({ authorization: reply.authorization });
  const range = request.headers.get('range');
  if (range) headers.set('range', range);
  return fetch(reply.url, {
    method: 'GET',
    headers,
    mode: 'cors',
    credentials: 'omit',
    redirect: 'error',
    cache: 'no-store',
  });
}
