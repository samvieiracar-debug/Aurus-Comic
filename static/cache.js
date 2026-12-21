(() => {
  "use strict";

  const limit = 128 * 1024 * 1024;
  const itemLimit = 12 * 1024 * 1024;
  let dbPromise;
  let epoch = 0;

  function open() {
    if (!dbPromise) {
      dbPromise = new Promise((resolve, reject) => {
        const request = indexedDB.open("estante-hq-leitura", 1);
        request.onupgradeneeded = () => {
          const db = request.result;
          db.createObjectStore("payloads");
          db.createObjectStore("entries", { keyPath: "key" }).createIndex("lastUsed", "lastUsed");
        };
        request.onsuccess = () => resolve(request.result);
        request.onerror = () => reject(request.error);
        request.onblocked = () => reject(new Error("Cache indisponível"));
      }).catch(() => null);
    }
    return dbPromise;
  }

  async function get(key) {
    try {
      const db = await open();
      if (!db) return null;
      return await new Promise((resolve, reject) => {
        const transaction = db.transaction(["entries", "payloads"], "readwrite");
        const payload = transaction.objectStore("payloads").get(key);
        const index = transaction.objectStore("entries");
        const entry = index.get(key);
        entry.onsuccess = () => {
          if (entry.result) index.put({ ...entry.result, lastUsed: Date.now() });
        };
        transaction.oncomplete = () => resolve(payload.result ?? null);
        transaction.onabort = () => reject(transaction.error);
      });
    } catch {
      return null;
    }
  }

  async function put(key, value) {
    const bytes = value.size ?? value.byteLength;
    if (!bytes || bytes > itemLimit) return;
    const generation = epoch;
    try {
      const db = await open();
      if (!db || generation !== epoch) return;
      await new Promise((resolve, reject) => {
        const transaction = db.transaction(["entries", "payloads"], "readwrite");
        const index = transaction.objectStore("entries");
        const payloads = transaction.objectStore("payloads");
        const existing = index.index("lastUsed").getAll();
        existing.onsuccess = () => {
          let size = existing.result.reduce((sum, entry) => entry.key === key ? sum : sum + entry.bytes, bytes);
          for (const entry of existing.result) {
            if (size <= limit) break;
            if (entry.key === key) continue;
            size -= entry.bytes;
            index.delete(entry.key);
            payloads.delete(entry.key);
          }
          payloads.put(value, key);
          index.put({ key, bytes, lastUsed: Date.now() });
        };
        transaction.oncomplete = resolve;
        transaction.onabort = () => reject(transaction.error);
      });
    } catch {
      // Reading continues when local storage is full or unavailable.
    }
  }

  async function clear() {
    epoch++;
    try {
      const db = await open();
      if (!db) return;
      await new Promise((resolve, reject) => {
        const transaction = db.transaction(["entries", "payloads"], "readwrite");
        transaction.objectStore("entries").clear();
        transaction.objectStore("payloads").clear();
        transaction.oncomplete = resolve;
        transaction.onabort = () => reject(transaction.error);
      });
    } catch {
      indexedDB.deleteDatabase("estante-hq-leitura");
    }
  }

  window.readingCache = { get, put, clear };
})();
