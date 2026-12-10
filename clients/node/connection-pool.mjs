import { responseReader } from './frames.mjs';

export function connectionPool(connect, maxConnections) {
  const idle = [], waiting = [];
  let size = 0, generation = 0;

  function disconnect(slot) {
    slot.connection?.close();
    slot.connection = slot.read = undefined;
  }

  return {
    get generation() { return generation; },
    close() {
      generation++;
      size -= idle.length;
      for (const slot of idle.splice(0)) disconnect(slot);
    },
    async request(request, requestedGeneration) {
      if (requestedGeneration !== generation) return;
      let slot = idle.pop();
      if (!slot) {
        if (size < maxConnections) {
          size++;
          slot = {};
        } else {
          slot = await new Promise(resolve => waiting.push(resolve));
        }
      }
      try {
        if (!slot.connection) {
          slot.connection = await connect();
          if (!slot.connection) return;
          slot.read = responseReader(slot.connection.readable);
        }
        const { writable } = slot.connection;
        await new Promise((ok, fail) => writable.write(request, error => error ? fail(error) : ok()));
        const result = await slot.read();
        if (result.close) disconnect(slot);
        return result;
      } catch (error) {
        if (!slot.connection) throw error;
        // The caller hasn't received any output without a terminal frame.
        disconnect(slot);
        return { fallback: true };
      } finally {
        if (requestedGeneration !== generation) disconnect(slot);
        const next = waiting.shift();
        if (next) next(slot);
        else if (slot.connection) idle.push(slot);
        else size--;
      }
    },
  };
}
