/**
 * The memory of a module that stopped, in bytes, when it ran out: it cannot grow by its own size. A large buffer
 * grows by doubling, so a module that cannot double failed to allocate, and a stop with room to spare is a bug.
 */
export function exhausted(memory: WebAssembly.Memory): number | null {
  const size = memory.buffer.byteLength;
  try {
    memory.grow(size / 65536);
    return null;
  } catch {
    return size;
  }
}
