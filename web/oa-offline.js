// Audio lives only in the origin-private file system. The shell cache never sees these bytes.
const transfers = new Map();
const openFiles = new Map();
const chunk = 4 * 1024 * 1024;

async function root() {
  if (!isSecureContext || !navigator.storage?.getDirectory || !navigator.locks) throw new Error('Storage unavailable');
  const directory = await navigator.storage.getDirectory();
  return directory.getDirectoryHandle('oa-books-v1', {create: true});
}

async function write(handle, data) {
  const stream = await handle.createWritable();
  try {
    await stream.write(data);
    await stream.close();
  } catch (error) {
    await stream.abort().catch(() => {});
    throw error;
  }
}

async function readText(dir, name) {
  try { return await (await (await dir.getFileHandle(name)).getFile()).text(); }
  catch (e) { if (e.name === 'NotFoundError') return null; throw e; }
}

async function transfer(dir, index, track, token, signal) {
  const size = track.size;
  if (!Number.isSafeInteger(size) || size <= 0) throw new Error('Unknown track size');
  for (let offset = 0; offset < size; offset += chunk) {
    const end = Math.min(offset + chunk, size) - 1;
    const handle = await dir.getFileHandle(`${index}-${offset}`, {create: true});
    if ((await handle.getFile()).size === end - offset + 1) continue;
    const response = await fetch(track.content_url, {
      headers: {Authorization: `Bearer ${token}`, Range: `bytes=${offset}-${end}`},
      cache: 'no-store', credentials: 'omit', redirect: 'error',
      signal: AbortSignal.any([signal, AbortSignal.timeout(60000)]),
    });
    if (response.status === 401) {
      await response.body?.cancel();
      const error = new Error('Unauthorized');
      error.name = 'UnauthorizedError';
      throw error;
    }
    if (response.status === 403) {
      await response.body?.cancel();
      const error = new Error('Forbidden');
      error.name = 'ForbiddenError';
      throw error;
    }
    if (response.status !== 206 || response.headers.get('Content-Range') !== `bytes ${offset}-${end}/${size}`) {
      await response.body?.cancel();
      throw new Error('Invalid byte range');
    }
    const data = await response.blob();
    if (data.size !== end - offset + 1) throw new Error('Incomplete byte range');
    signal.throwIfAborted();
    await write(handle, data);
  }
}

export async function pin(id, manifest, token) {
  const controller = new AbortController();
  transfers.set(id, controller);
  try {
    await navigator.locks.request(`oa:${id}`, {signal: controller.signal}, async () => {
      const directory = await root();
      const name = encodeURIComponent(id);
      let dir = await directory.getDirectoryHandle(name, {create: true});
      const {tracks} = JSON.parse(manifest);
      if (!tracks.length) throw new Error('No tracks');
      const fingerprint = JSON.stringify(tracks);
      try {
        if (await readText(dir, 'tracks') !== fingerprint) {
          await directory.removeEntry(name, {recursive: true});
          dir = await directory.getDirectoryHandle(name, {create: true});
          await write(await dir.getFileHandle('tracks', {create: true}), fingerprint);
        }
        for (const [index, track] of tracks.entries()) {
          await transfer(dir, index, track, token, controller.signal);
        }
        controller.signal.throwIfAborted();
        await write(await dir.getFileHandle('complete', {create: true}), manifest);
      } catch (error) {
        if (error?.name === 'QuotaExceededError' && !(await readText(dir, 'complete'))) {
          await directory.removeEntry(name, {recursive: true}).catch(() => {});
        }
        throw error;
      }
    });
  } finally {
    if (transfers.get(id) === controller) transfers.delete(id);
  }
}

async function files(dir, tracks) {
  if (!tracks.length) throw new Error('No tracks');
  const result = [];
  for (const [index, track] of tracks.entries()) {
    if (!Number.isSafeInteger(track.size) || track.size <= 0) throw new Error('Invalid track');
    const parts = [];
    for (let offset = 0; offset < track.size; offset += chunk) {
      const file = await (await dir.getFileHandle(`${index}-${offset}`)).getFile();
      if (file.size !== Math.min(chunk, track.size - offset)) throw new Error('Incomplete download');
      parts.push(file);
    }
    result.push(new Blob(parts, {type: track.mime_type}));
  }
  return result;
}

export async function catalog() {
  const result = [];
  for await (const [name, dir] of (await root()).entries()) {
    try {
      const json = await readText(dir, 'complete');
      if (!json) continue;
      const data = JSON.parse(json);
      if (name !== encodeURIComponent(data.book.id)) continue;
      await files(dir, data.tracks);
      result.push(data);
    } catch (error) {
      console.warn('Offline book unavailable:', error.name);
    }
  }
  return JSON.stringify(result);
}

export async function openBook(id) {
  const dir = await (await root()).getDirectoryHandle(encodeURIComponent(id));
  const json = await readText(dir, 'complete');
  if (!json) throw new Error('Not found');
  const {tracks} = JSON.parse(json);
  const blobs = await files(dir, tracks);
  release(id);
  const urls = blobs.map(blob => URL.createObjectURL(blob));
  openFiles.set(id, urls);
  return JSON.stringify(urls);
}

export function release(id) {
  for (const url of openFiles.get(id) ?? []) URL.revokeObjectURL(url);
  openFiles.delete(id);
}

export async function forget(id) {
  transfers.get(id)?.abort();
  release(id);
  await navigator.locks.request(`oa:${id}`, async () => {
    try { await (await root()).removeEntry(encodeURIComponent(id), {recursive: true}); }
    catch (error) { if (error.name !== 'NotFoundError') throw error; }
  });
}

export async function forgetSource(prefix) {
  for (const [id, controller] of transfers.entries()) {
    if (id.startsWith(prefix)) controller.abort();
  }
  for (const id of [...openFiles.keys()]) {
    if (id.startsWith(prefix)) release(id);
  }
  const dir = await root();
  const matches = [];
  for await (const [name] of dir.entries()) {
    let id;
    try { id = decodeURIComponent(name); } catch { continue; }
    if (id.startsWith(prefix)) matches.push([name, id]);
  }
  for (const [name, id] of matches) {
    await navigator.locks.request(`oa:${id}`, async () => {
      try { await dir.removeEntry(name, {recursive: true}); }
      catch (error) { if (error.name !== 'NotFoundError') throw error; }
    });
  }
}
