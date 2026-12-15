/** Bound concurrent project reads, even on a degraded service. */
export async function readProjects(
  ids: readonly string[],
  read: (id: string) => Promise<unknown>,
  signal?: AbortSignal,
): Promise<void> {
  let next = 0;
  async function worker() {
    while (!signal?.aborted && next < ids.length) await read(ids[next++]!);
  }
  await Promise.all(Array.from({ length: Math.min(4, ids.length) }, worker));
}
