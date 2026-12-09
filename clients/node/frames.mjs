export const MAX_BYTES = 1 << 20;
const utf8 = new TextDecoder('utf-8', { fatal: true, ignoreBOM: true });
const kinds = ['stream', 'exit', 'fallback', 'error'];

export function responseReader(readable) {
  const chunks = readable[Symbol.asyncIterator]();
  let chunk = Buffer.alloc(0);
  async function refill() {
    const next = await chunks.next();
    if (next.done) throw new Error('Incomplete gitd response');
    chunk = next.value;
  }

  async function header() {
    const parts = [];
    let size = 0;
    for (;;) {
      if (!chunk.length) await refill();
      const lf = chunk.indexOf(10);
      const length = lf < 0 ? chunk.length : lf + 1;
      size += length;
      if (size > 4096) throw new Error('gitd header exceeds 4096 bytes');
      parts.push(chunk.subarray(0, length));
      chunk = chunk.subarray(length);
      if (lf >= 0) break;
    }
    const integers = new WeakMap();
    const fields = JSON.parse(utf8.decode(Buffer.concat(parts)), function (key, value, context) {
      // Rust distinguishes integer tokens from floats, even for 1.0 and 1e0.
      if (key === 'len' || key === 'exit') {
        if (/^-?\d+$/.test(context.source)) {
          if (!integers.has(this)) integers.set(this, new Set());
          integers.get(this).add(key);
        }
      }
      return value;
    });
    if (!fields || typeof fields !== 'object' || Array.isArray(fields)) {
      throw new Error('gitd header must be an object');
    }
    const present = kinds.filter(kind => Object.hasOwn(fields, kind));
    const { stream, len, exit, route, fallback, error, message } = fields;
    const kind = present[0];
    const valid = {
      stream: ['stdout', 'stderr'].includes(stream) && integers.get(fields)?.has('len') &&
        len >= 0 && len <= MAX_BYTES && !Object.is(len, -0),
      exit: integers.get(fields)?.has('exit') && exit >= -(2 ** 31) && exit < 2 ** 31 &&
        !Object.is(exit, -0) && ['native', 'git'].includes(route),
      fallback: fallback === true,
      error: typeof error === 'string' && typeof message === 'string',
    };
    if (present.length !== 1 || !valid[kind] ||
        (kind !== 'stream' && Object.hasOwn(fields, 'len'))) {
      throw new Error('Invalid gitd frame header');
    }
    return fields;
  }

  return async function readResponse() {
    const output = { stdout: [], stderr: [] };
    let hasData = false;
    for (;;) {
      const frame = await header();
      if (Object.hasOwn(frame, 'exit')) {
        return { stdout: Buffer.concat(output.stdout), stderr: Buffer.concat(output.stderr),
          code: frame.exit, route: frame.route, daemon: true };
      }
      if (!Object.hasOwn(frame, 'stream')) {
        if (hasData) throw new Error('gitd fallback or error followed output');
        return { fallback: true, close: Object.hasOwn(frame, 'error') };
      }
      hasData = true;
      for (let left = frame.len; left > 0;) {
        if (!chunk.length) await refill();
        const length = Math.min(left, chunk.length);
        output[frame.stream].push(chunk.subarray(0, length));
        chunk = chunk.subarray(length);
        left -= length;
      }
    }
  };
}
