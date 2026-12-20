// A draft can change while its previous revision is still being written.
// Coalesce intermediate edits, but always wait for the last accepted revision
// before dispatching a prompt or allowing the window to close.
export class DraftWrites {
  private edit = 0
  private saved = 0
  private pending?: Promise<void>
  private timer?: ReturnType<typeof setTimeout>

  constructor(
    private readonly save: () => Promise<void>,
    private readonly report: (error: unknown) => void,
  ) {}

  get dirty() {
    return this.saved !== this.edit
  }

  change() {
    this.edit++
    clearTimeout(this.timer)
    this.timer = setTimeout(() => {
      void this.flush().catch(this.report)
    }, 180)
  }

  async flush(): Promise<void> {
    clearTimeout(this.timer)
    while (this.dirty) {
      if (!this.pending) {
        const edit = this.edit
        this.pending = this.save()
          .then(() => { this.saved = edit })
          .finally(() => { this.pending = undefined })
      }
      await this.pending
    }
  }
}
