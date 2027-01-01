import { noteTyping, setShotNotes, type Shot } from "./api";

export class NoteDrafts {
  private readonly drafts = new Map<number, string>();
  private readonly listeners = new Set<() => void>();
  private saving: Promise<unknown> = Promise.resolve();

  readonly subscribe = (listener: () => void) => {
    this.listeners.add(listener);
    return () => void this.listeners.delete(listener);
  };

  get(id: number): string | undefined {
    return this.drafts.get(id);
  }

  unsaved(): [number, string][] {
    return [...this.drafts];
  }

  write(id: number, text: string) {
    const first = !this.drafts.has(id);
    this.drafts.set(id, text);
    if (first) this.tell(id, true);
    this.changed();
  }

  drop(id: number) {
    if (!this.drafts.delete(id)) return;
    this.tell(id, false);
    this.changed();
  }

  save(id: number, onSaved: (shot: Shot) => void): Promise<void> {
    const saved = this.saving.then(async () => {
      const text = this.drafts.get(id);
      if (text === undefined) return;
      onSaved(await setShotNotes(id, text));
      if (this.drafts.get(id) === text) this.drop(id);
    });
    this.saving = saved.catch(() => undefined);
    return saved;
  }

  private tell(id: number, typing: boolean) {
    noteTyping(id, typing).catch(() => undefined);
  }

  private changed() {
    for (const listener of this.listeners) listener();
  }
}
