export class SerializedNoteSaveQueue<T> {
  private revision = 0;
  private tail: Promise<void> = Promise.resolve();

  markDirty(): void {
    this.revision += 1;
  }

  async save(snapshot: T, persist: (snapshot: T) => Promise<void>): Promise<boolean> {
    const revision = this.revision;
    const operation = this.tail.then(() => persist(snapshot));

    // A failed write must not poison the queue; later snapshots still need a chance
    // to persist after the underlying storage problem is corrected.
    this.tail = operation.then(
      () => undefined,
      () => undefined,
    );

    await operation;
    return revision === this.revision;
  }
}
