import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { placeTip, splitTip } from "./tip";
import "./tips.css";

export const TIP_DELAY_MS = 450;

interface Shown {
  title: string;
  owner: Element;
  pointerX: number | null;
}

function isCovered(owner: Element): boolean {
  if (owner.getAttribute("aria-expanded") === "true") return true;
  const menu = document.querySelector('[role="menu"]');
  return menu !== null && !menu.contains(owner);
}

function repeatsLabel(owner: Element, title: string): boolean {
  let label = owner;
  if (label.textContent?.trim() !== title) return false;
  for (let inner: Element | undefined = label; inner; inner = [...label.children].find((child) => child.textContent?.trim() === title)) label = inner;
  return label.scrollWidth <= label.clientWidth || label.clientWidth === 0;
}

export default function Tips() {
  const [shown, setShown] = useState<Shown | null>(null);
  const ref = useRef<HTMLDivElement>(null);

  useLayoutEffect(() => {
    const tip = ref.current;
    if (!tip || !shown) return;
    const { left, top } = placeTip(
      shown.owner.getBoundingClientRect(),
      { width: tip.offsetWidth, height: tip.offsetHeight },
      { width: window.innerWidth, height: window.innerHeight },
      shown.pointerX,
    );
    tip.style.left = `${left}px`;
    tip.style.top = `${top}px`;
  }, [shown]);

  useEffect(() => {
    const held = new Map<Element, string>();
    let owner: Element | null = null;
    let pointerX: number | null = null;
    let timer: number | undefined;

    const hide = () => {
      window.clearTimeout(timer);
      setShown(null);
    };

    const hold = (element: Element) => {
      held.set(element, element.getAttribute("title") ?? "");
      element.removeAttribute("title");
      titles.observe(element, { attributeFilter: ["title"] });
    };

    const titles = new MutationObserver((changes) => {
      for (const { target } of changes) {
        if (!(target instanceof Element) || !target.hasAttribute("title")) continue;
        hold(target);
        if (target === owner) setShown((now) => now && { ...now, title: held.get(target) ?? "" });
      }
    });

    const release = () => {
      hide();
      titles.disconnect();
      for (const [element, title] of held) if (!element.hasAttribute("title")) element.setAttribute("title", title);
      held.clear();
      owner = null;
    };

    const showLater = (from: Element, title: () => string | null | undefined, atPointer: boolean) => {
      window.clearTimeout(timer);
      timer = window.setTimeout(() => {
        const text = title();
        if (text && from.isConnected && !isCovered(from) && !repeatsLabel(from, text)) setShown({ title: text, owner: from, pointerX: atPointer ? pointerX : null });
      }, TIP_DELAY_MS);
    };

    const onOver = (event: PointerEvent) => {
      if (event.pointerType === "touch" || !(event.target instanceof Element)) return;
      let next: Element | null = event.target;
      while (next && !next.hasAttribute("title") && !held.has(next)) next = next.parentElement;
      if (next === owner) return;
      release();
      if (!next) return;
      owner = next;
      const from = next;
      for (let each: Element | null = next; each; each = each.parentElement) if (each.hasAttribute("title")) hold(each);
      if (event.buttons === 0) showLater(from, () => held.get(from), true);
    };
    const onMove = (event: PointerEvent) => {
      pointerX = event.clientX;
    };
    const onOut = (event: PointerEvent) => {
      if (event.relatedTarget === null) release();
    };
    const onFocus = (event: FocusEvent) => {
      const from = event.target;
      if (!(from instanceof Element) || !from.hasAttribute("title") || !from.matches(":focus-visible")) return;
      showLater(from, () => from.getAttribute("title"), false);
    };

    const options = { capture: true, passive: true };
    document.addEventListener("pointerover", onOver, options);
    document.addEventListener("pointermove", onMove, options);
    document.addEventListener("pointerout", onOut, options);
    document.addEventListener("pointerdown", hide, options);
    document.addEventListener("wheel", hide, options);
    document.addEventListener("keydown", hide, options);
    document.addEventListener("focusin", onFocus, options);
    document.addEventListener("focusout", hide, options);
    window.addEventListener("blur", hide);
    return () => {
      release();
      document.removeEventListener("pointerover", onOver, options);
      document.removeEventListener("pointermove", onMove, options);
      document.removeEventListener("pointerout", onOut, options);
      document.removeEventListener("pointerdown", hide, options);
      document.removeEventListener("wheel", hide, options);
      document.removeEventListener("keydown", hide, options);
      document.removeEventListener("focusin", onFocus, options);
      document.removeEventListener("focusout", hide, options);
      window.removeEventListener("blur", hide);
    };
  }, []);

  if (!shown) return null;
  const { name, key } = splitTip(shown.title);
  return (
    <div ref={ref} className="tip" role="tooltip">
      {name}
      {key && <kbd>{key}</kbd>}
    </div>
  );
}
