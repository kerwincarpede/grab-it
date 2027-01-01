const dialogs: HTMLElement[] = [];
let hidden = new Set<HTMLElement>();

export const topDialog = () => dialogs[dialogs.length - 1];

export function openDialog(dialog: HTMLElement): () => void {
  dialogs.push(dialog);
  return () => {
    dialogs.splice(dialogs.indexOf(dialog), 1);
    isolateTopDialog();
  };
}

export function isolateTopDialog() {
  const behind = new Set<HTMLElement>();
  for (let inside = topDialog(); inside?.parentElement && inside !== document.body; inside = inside.parentElement) {
    for (const other of inside.parentElement.children) {
      if (other === inside || !(other instanceof HTMLElement)) continue;
      if (!other.hasAttribute("inert") || hidden.has(other)) behind.add(other);
    }
  }
  for (const element of hidden) if (!behind.has(element)) element.removeAttribute("inert");
  for (const element of behind) element.setAttribute("inert", "");
  hidden = behind;
}

export function nextFocus(items: HTMLElement[], from: Node, back: boolean): HTMLElement | undefined {
  const ordered = back ? [...items].reverse() : items;
  const side = back ? Node.DOCUMENT_POSITION_PRECEDING : Node.DOCUMENT_POSITION_FOLLOWING;
  return ordered.find((item) => from.compareDocumentPosition(item) & side) ?? ordered[0];
}
