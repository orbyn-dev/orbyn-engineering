/** The branch a branch list read says is current: undefined until read, null when none is (a detached HEAD). */
export const listedCurrent = (read: { status: string; data: readonly { name: string; current: boolean }[] | null }): string | null | undefined =>
  read.status === "ready" && read.data ? (read.data.find((branch) => branch.current)?.name ?? null) : undefined;
