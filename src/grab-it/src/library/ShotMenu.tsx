import { useEffect, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { isComposing } from "../app/composing";
import { formatBytes, formatElapsed } from "../quick/api";
import { isRecording, itemCount, parseTags, splitFileName, type Shot } from "./api";
import {
  CheckIcon,
  ChevronRightIcon,
  CopyFileIcon,
  CopyIcon,
  DeleteForeverIcon,
  DuplicateIcon,
  EditIcon,
  ExportIcon,
  ExternalIcon,
  FolderIcon,
  FolderOpenIcon,
  InfoIcon,
  LinkIcon,
  OpenWithIcon,
  PinIcon,
  PlayIcon,
  PlusIcon,
  RenameIcon,
  SparkleIcon,
  StarIcon,
  TagIcon,
  TextIcon,
  TrashIcon,
} from "./icons";

export type ShotMenuAction =
  | "open"
  | "play"
  | "openExternal"
  | "openWith"
  | "copy"
  | "copyOriginal"
  | "copyFile"
  | "copyText"
  | "copyPath"
  | "pin"
  | "keep"
  | "redescribe"
  | "reveal"
  | "openFolder"
  | "details"
  | "rename"
  | "duplicate"
  | "export"
  | "tags"
  | "trash"
  | "delete";

interface Entry {
  action: ShotMenuAction;
  label: string;
  icon: ReactNode;
  danger?: boolean;
  confirm?: string;
  submenu?: boolean;
}

type Row = Entry | "separator";

function fileManager(): string {
  const platform = typeof navigator === "undefined" ? "" : navigator.userAgent;
  if (/Mac/i.test(platform)) return "Finder";
  if (/Windows/i.test(platform)) return "Explorer";
  return "file manager";
}

function shotMenuRows(shot: Shot, { aiOff, openWith }: { aiOff: boolean; openWith: boolean }): Row[] {
  const recording = isRecording(shot);
  const chooser: Entry[] = openWith ? [{ action: "openWith", label: "Open with…", icon: <OpenWithIcon /> }] : [];
  const edit: Row[] = [
    { action: "rename", label: "Rename…", icon: <RenameIcon /> },
    { action: "duplicate", label: "Duplicate", icon: <DuplicateIcon /> },
    { action: "export", label: "Export…", icon: <ExportIcon /> },
  ];
  const copyFile: Entry = { action: "copyFile", label: "Copy as file", icon: <CopyFileIcon /> };
  const tags: Entry = { action: "tags", label: "Add tag", icon: <TagIcon />, submenu: true };
  const keep: Entry = {
    action: "keep",
    label: shot.keep ? "Stop keeping forever" : "Keep forever",
    icon: <StarIcon filled={shot.keep === true} />,
  };
  const files: Row[] = [
    { action: "reveal", label: `Show in ${fileManager()}`, icon: <FolderIcon /> },
    { action: "openFolder", label: "Open containing folder", icon: <FolderOpenIcon /> },
    { action: "copyPath", label: "Copy file path", icon: <LinkIcon /> },
  ];
  const remove: Row[] = [
    { action: "trash", label: "Move to Trash", icon: <TrashIcon /> },
    {
      action: "delete",
      label: "Delete permanently…",
      icon: <DeleteForeverIcon />,
      danger: true,
      confirm: "Click again to delete for good",
    },
  ];
  if (recording) {
    return [
      { action: "play", label: "Play", icon: <PlayIcon /> },
      ...(shot.kind === "video" ? [{ action: "open", label: "Edit in recording editor", icon: <EditIcon /> } as Entry] : []),
      ...chooser,
      "separator",
      copyFile,
      "separator",
      ...edit,
      "separator",
      ...files,
      "separator",
      tags,
      keep,
      { action: "details", label: "Show details", icon: <InfoIcon /> },
      "separator",
      ...remove,
    ];
  }
  return [
    { action: "open", label: "Open in editor", icon: <EditIcon /> },
    { action: "openExternal", label: "Open in default app", icon: <ExternalIcon /> },
    ...chooser,
    "separator",
    { action: "copy", label: "Copy image", icon: <CopyIcon /> },
    ...(typeof shot.editedAt === "number" ? [{ action: "copyOriginal", label: "Copy original image", icon: <CopyIcon /> } as Entry] : []),
    copyFile,
    { action: "copyText", label: "Copy text in image", icon: <TextIcon /> },
    { action: "pin", label: "Pin to screen", icon: <PinIcon /> },
    "separator",
    ...edit,
    "separator",
    ...files,
    "separator",
    tags,
    keep,
    ...(aiOff ? [] : [{ action: "redescribe", label: "Analyse again", icon: <SparkleIcon /> } as Entry]),
    { action: "details", label: "Show details", icon: <InfoIcon /> },
    "separator",
    ...remove,
  ];
}

function bulkMenuRows(shots: Shot[]): Row[] {
  const kept = shots.every((item) => item.keep === true);
  return [
    { action: "tags", label: "Add tag", icon: <TagIcon />, submenu: true },
    { action: "keep", label: kept ? "Stop keeping forever" : "Keep forever", icon: <StarIcon filled={kept} /> },
    { action: "export", label: "Export to folder…", icon: <ExportIcon /> },
    "separator",
    { action: "trash", label: "Move to Trash", icon: <TrashIcon /> },
    {
      action: "delete",
      label: "Delete permanently…",
      icon: <DeleteForeverIcon />,
      danger: true,
      confirm: `Click again to delete ${shots.length} for good`,
    },
  ];
}

function bulkMeta(shots: Shot[]): string {
  const recordings = shots.filter(isRecording).length;
  const screenshots = shots.length - recordings;
  return [
    screenshots > 0 ? (screenshots === 1 ? "1 screenshot" : `${screenshots} screenshots`) : null,
    recordings > 0 ? (recordings === 1 ? "1 recording" : `${recordings} recordings`) : null,
  ]
    .filter(Boolean)
    .join(" · ");
}

function headerMeta(shot: Shot): string {
  if (isRecording(shot)) {
    return [
      shot.kind === "gif" ? "GIF" : "Video",
      shot.durationMs != null ? formatElapsed(shot.durationMs) : null,
      shot.bytes != null ? formatBytes(shot.bytes) : null,
    ]
      .filter(Boolean)
      .join(" · ");
  }
  return ["Screenshot", shot.width > 0 ? `${shot.width} × ${shot.height}` : null, shot.app].filter(Boolean).join(" · ");
}

const EDGE = 8;

const SUBMENU_WIDTH = 210;

const SUGGESTED_TAGS = 8;

interface ShotMenuProps {
  shot: Shot;
  x: number;
  y: number;
  aiOff: boolean;
  openWith?: boolean;
  preview: ReactNode;
  onAction: (shot: Shot, action: ShotMenuAction) => void;
  onRename: (shot: Shot, name: string) => Promise<void>;
  tagOptions?: string[];
  onTags?: (shot: Shot, tags: string[]) => Promise<void>;
  selection?: Shot[];
  onBulkAction?: (shots: Shot[], action: ShotMenuAction) => void;
  onBulkTags?: (shots: Shot[], change: { add: string[]; remove: string[] }) => Promise<void>;
  onClose: () => void;
}

function failure(err: unknown, fallback: string): string {
  if (typeof err === "string") return err;
  if (err instanceof Error) return err.message;
  return fallback;
}

const hasTag = (tags: string[], tag: string) => tags.some((item) => item.toLowerCase() === tag.toLowerCase());

function tagsOn(shots: Shot[]): string[] {
  const found = new Map<string, { tag: string; count: number; order: number }>();
  for (const item of shots) {
    for (const tag of item.tags) {
      const known = found.get(tag.toLowerCase());
      if (known) known.count += 1;
      else found.set(tag.toLowerCase(), { tag, count: 1, order: found.size });
    }
  }
  return [...found.values()].sort((a, b) => b.count - a.count || a.order - b.order).map(({ tag }) => tag);
}

export function ShotMenu({
  shot,
  x,
  y,
  aiOff,
  openWith = false,
  preview,
  onAction,
  onRename,
  tagOptions = [],
  onTags,
  selection,
  onBulkAction,
  onBulkTags,
  onClose,
}: ShotMenuProps) {
  const bulk = selection !== undefined && selection.length > 1 ? selection : null;
  const root = useRef<HTMLDivElement>(null);
  const list = useRef<HTMLDivElement>(null);
  const movedByKey = useRef(false);
  const scrolledByKey = useRef(false);
  const pointer = useRef({ x, y });
  const nameField = useRef<HTMLInputElement>(null);
  const tagField = useRef<HTMLInputElement>(null);
  const tagsItem = useRef<HTMLDivElement>(null);
  const submenu = useRef<HTMLDivElement>(null);
  const [position, setPosition] = useState({ left: x, top: y, ready: false });
  const rows = bulk ? bulkMenuRows(bulk) : shotMenuRows(shot, { aiOff, openWith });
  const entries = rows.filter((row): row is Entry => row !== "separator");
  const [active, setActive] = useState(0);
  const [armed, setArmed] = useState<ShotMenuAction | null>(null);
  const [draft, setDraft] = useState<string | null>(null);
  const [renameError, setRenameError] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const renaming = draft !== null;
  const { stem, extension } = splitFileName(shot.fileName);

  const [optimistic, setOptimistic] = useState<string[] | null>(null);
  const tags = optimistic ?? shot.tags;
  const [bulkOverrides, setBulkOverrides] = useState<Record<string, boolean> | null>(null);
  function tagState(tag: string): "true" | "false" | "mixed" {
    if (!bulk) return hasTag(tags, tag) ? "true" : "false";
    const override = bulkOverrides?.[tag.toLowerCase()];
    if (override !== undefined) return override ? "true" : "false";
    const count = bulk.filter((item) => hasTag(item.tags, tag)).length;
    if (count === bulk.length) return "true";
    return count === 0 ? "false" : "mixed";
  }
  const [tagRows, setTagRows] = useState<string[] | null>(null);
  const tagsOpen = tagRows !== null;
  const [tagActive, setTagActive] = useState(-1);
  const [tagDraft, setTagDraft] = useState<string | null>(null);
  const [tagError, setTagError] = useState<string | null>(null);
  const typingTag = tagDraft !== null;
  const [subPosition, setSubPosition] = useState<{ top: number; left: boolean }>({ top: 0, left: false });
  const tagCount = tagRows?.length ?? 0;
  const tagSaves = useRef<Promise<unknown>>(Promise.resolve());
  const pendingTags = useRef(0);

  useEffect(() => {
    if (typingTag) tagField.current?.focus({ preventScroll: true });
  }, [typingTag]);

  function placeTags() {
    if (!root.current || !tagsItem.current) return;
    const menu = root.current.getBoundingClientRect();
    const height = submenu.current?.getBoundingClientRect().height ?? 0;
    const left = menu.right + SUBMENU_WIDTH > window.innerWidth - EDGE;
    let top = tagsItem.current.offsetTop - (list.current?.scrollTop ?? 0) - 4;
    const overflow = menu.top + top + height - (window.innerHeight - EDGE);
    if (overflow > 0) top = Math.max(EDGE - menu.top, top - overflow);
    setSubPosition({ top, left });
  }

  useLayoutEffect(() => {
    if (tagsOpen) placeTags();
  }, [tagsOpen, tagCount]);

  useEffect(() => {
    if (!movedByKey.current) return;
    movedByKey.current = false;
    const before = list.current?.scrollTop;
    list.current?.querySelector(".is-active")?.scrollIntoView?.({ block: "nearest" });
    scrolledByKey.current = list.current?.scrollTop !== before;
  }, [active]);

  function pointerStayed(event: React.MouseEvent) {
    const stayed = scrolledByKey.current && event.clientX === pointer.current.x && event.clientY === pointer.current.y;
    if (!stayed) scrolledByKey.current = false;
    return stayed;
  }

  useEffect(() => {
    if (!renaming) return;
    nameField.current?.focus({ preventScroll: true });
    nameField.current?.select();
  }, [renaming]);

  useLayoutEffect(() => {
    const menu = root.current;
    if (!menu) return;
    const { width, height } = menu.getBoundingClientRect();
    const room = { w: window.innerWidth, h: window.innerHeight };
    let left = x;
    let top = y;
    if (left + width > room.w - EDGE) left = Math.max(EDGE, x - width);
    if (top + height > room.h - EDGE) top = Math.max(EDGE, room.h - EDGE - height);
    setPosition({ left, top, ready: true });
  }, [x, y]);

  useEffect(() => {
    root.current?.focus({ preventScroll: true });
  }, []);

  useEffect(() => {
    const onDown = (event: MouseEvent) => {
      if (root.current && !root.current.contains(event.target as Node)) onClose();
    };
    const onScroll = (event: Event) => {
      if (root.current && !root.current.contains(event.target as Node)) onClose();
    };
    document.addEventListener("mousedown", onDown, true);
    document.addEventListener("scroll", onScroll, true);
    window.addEventListener("resize", onClose);
    window.addEventListener("blur", onClose);
    return () => {
      document.removeEventListener("mousedown", onDown, true);
      document.removeEventListener("scroll", onScroll, true);
      window.removeEventListener("resize", onClose);
      window.removeEventListener("blur", onClose);
    };
  }, [onClose]);

  function openTags(active: number) {
    const own = bulk ? tagsOn(bulk) : tags;
    if (!tagsOpen) setTagRows([...own, ...tagOptions.filter((tag) => !hasTag(own, tag)).slice(0, SUGGESTED_TAGS)]);
    setTagActive(active);
    setArmed(null);
  }

  function closeTags() {
    setTagRows(null);
    setTagActive(-1);
    setTagDraft(null);
    setTagError(null);
    root.current?.focus({ preventScroll: true });
  }

  function saveTags(next: string[]) {
    if (!onTags) return;
    setOptimistic(next);
    setTagError(null);
    pendingTags.current += 1;
    tagSaves.current = tagSaves.current
      .then(() => onTags(shot, next))
      .catch((err: unknown) => setTagError(failure(err, "Could not save the tags.")))
      .finally(() => {
        pendingTags.current -= 1;
        if (pendingTags.current === 0) setOptimistic(null);
      });
  }

  function saveBulkTags(change: { add: string[]; remove: string[] }) {
    if (!bulk || !onBulkTags) return;
    const shots = bulk;
    setBulkOverrides((current) => {
      const next = { ...current };
      for (const tag of change.add) next[tag.toLowerCase()] = true;
      for (const tag of change.remove) next[tag.toLowerCase()] = false;
      return next;
    });
    setTagError(null);
    pendingTags.current += 1;
    tagSaves.current = tagSaves.current
      .then(() => onBulkTags(shots, change))
      .catch((err: unknown) => setTagError(failure(err, "Could not save the tags.")))
      .finally(() => {
        pendingTags.current -= 1;
        if (pendingTags.current === 0) setBulkOverrides(null);
      });
  }

  function toggleTag(tag: string) {
    if (bulk) {
      if (tagState(tag) === "true") saveBulkTags({ add: [], remove: [tag] });
      else saveBulkTags({ add: [tag], remove: [] });
      return;
    }
    saveTags(hasTag(tags, tag) ? tags.filter((item) => item.toLowerCase() !== tag.toLowerCase()) : [...tags, tag]);
  }

  function startNewTag() {
    setTagActive(tagRows?.length ?? 0);
    setTagError(null);
    setTagDraft("");
  }

  function cancelNewTag() {
    setTagDraft(null);
    root.current?.focus({ preventScroll: true });
  }

  function saveNewTag() {
    if (tagDraft === null) return;
    const added: string[] = [];
    for (const tag of parseTags(tagDraft)) {
      if (tagState(tag) !== "true" && !hasTag(added, tag)) added.push(tag);
    }
    setTagDraft(null);
    root.current?.focus({ preventScroll: true });
    if (added.length === 0) return;
    const rows = tagRows ?? [];
    const listed = [...rows, ...added.filter((tag) => !hasTag(rows, tag))];
    setTagRows(listed);
    setTagActive(listed.length);
    if (bulk) saveBulkTags({ add: added, remove: [] });
    else saveTags([...tags, ...added]);
  }

  function runTag(index: number) {
    const rows = tagRows ?? [];
    if (index === rows.length) startNewTag();
    else if (rows[index] !== undefined) toggleTag(rows[index]);
  }

  function onTagKeyDown(event: globalThis.KeyboardEvent) {
    const count = (tagRows?.length ?? 0) + 1;
    switch (event.key) {
      case "ArrowDown":
        event.preventDefault();
        setTagActive((tagActive + 1 + count) % count);
        break;
      case "ArrowUp":
        event.preventDefault();
        setTagActive((Math.max(tagActive, 0) - 1 + count) % count);
        break;
      case "Home":
        event.preventDefault();
        setTagActive(0);
        break;
      case "End":
        event.preventDefault();
        setTagActive(count - 1);
        break;
      case "Enter":
      case " ":
        event.preventDefault();
        runTag(tagActive);
        break;
      case "ArrowLeft":
      case "Escape":
        event.preventDefault();
        closeTags();
        break;
      case "Tab":
        event.preventDefault();
        onClose();
        break;
      default:
        if (event.key.length === 1 && !event.metaKey && !event.ctrlKey && !event.altKey) {
          event.preventDefault();
          const rows = tagRows ?? [];
          const letter = event.key.toLowerCase();
          for (let step = 1; step <= rows.length; step++) {
            const index = (Math.max(tagActive, 0) + step) % rows.length;
            if (rows[index].toLowerCase().startsWith(letter)) {
              setTagActive(index);
              break;
            }
          }
        }
    }
  }

  function run(entry: Entry) {
    if (entry.submenu) {
      openTags(0);
      return;
    }
    if (entry.action === "rename") {
      if (tagsOpen) closeTags();
      setArmed(null);
      setRenameError(null);
      setDraft(stem);
      return;
    }
    if (entry.confirm && armed !== entry.action) {
      setArmed(entry.action);
      return;
    }
    onClose();
    if (bulk) onBulkAction?.(bulk, entry.action);
    else onAction(shot, entry.action);
  }

  function cancelRename() {
    setDraft(null);
    setRenameError(null);
    root.current?.focus({ preventScroll: true });
  }

  function saveRename() {
    if (draft === null || saving) return;
    const name = draft.trim();
    if (!name) {
      setRenameError("Give it a name.");
      return;
    }
    if (name === stem) {
      onClose();
      return;
    }
    setSaving(true);
    onRename(shot, name).then(
      () => onClose(),
      (err: unknown) => {
        setSaving(false);
        setRenameError(failure(err, "Could not rename it."));
        nameField.current?.focus({ preventScroll: true });
      },
    );
  }

  function move(index: number) {
    movedByKey.current = true;
    setActive((index + entries.length) % entries.length);
    setArmed(null);
    if (tagsOpen) closeTags();
  }

  function onKeyDown(event: globalThis.KeyboardEvent) {
    if (isComposing(event)) {
      event.stopPropagation();
      return;
    }
    if (renaming) {
      if (event.key === "Enter" || event.key === "Escape") {
        event.preventDefault();
        event.stopPropagation();
        if (event.key === "Enter") saveRename();
        else cancelRename();
      }
      return;
    }
    if (tagDraft !== null) {
      if (event.key === "Enter" || event.key === "Escape") {
        event.preventDefault();
        event.stopPropagation();
        if (event.key === "Enter") saveNewTag();
        else cancelNewTag();
      }
      return;
    }
    event.stopPropagation();
    if (tagsOpen && tagActive >= 0) {
      onTagKeyDown(event);
      return;
    }
    if (tagsOpen && event.key === "ArrowRight") {
      event.preventDefault();
      setTagActive(0);
      return;
    }
    switch (event.key) {
      case "ArrowDown":
        event.preventDefault();
        move(active + 1);
        break;
      case "ArrowUp":
        event.preventDefault();
        move(active - 1);
        break;
      case "Home":
        event.preventDefault();
        move(0);
        break;
      case "End":
        event.preventDefault();
        move(entries.length - 1);
        break;
      case "ArrowRight":
        event.preventDefault();
        if (entries[active]?.submenu) openTags(0);
        break;
      case "Enter":
      case " ":
        event.preventDefault();
        if (entries[active]) run(entries[active]);
        break;
      case "Escape":
        event.preventDefault();
        event.stopPropagation();
        onClose();
        break;
      case "Tab":
        event.preventDefault();
        onClose();
        break;
      case "Shift":
      case "Control":
      case "Alt":
      case "Meta":
        break;
      default:
        event.preventDefault();
        if (event.key.length === 1 && !event.metaKey && !event.ctrlKey && !event.altKey) {
          const letter = event.key.toLowerCase();
          for (let step = 1; step <= entries.length; step++) {
            const index = (active + step) % entries.length;
            if (entries[index].label.toLowerCase().startsWith(letter)) {
              move(index);
              break;
            }
          }
        }
    }
  }

  const keyHandler = useRef(onKeyDown);
  useEffect(() => {
    keyHandler.current = onKeyDown;
  });
  useEffect(() => {
    const listener = (event: globalThis.KeyboardEvent) => keyHandler.current(event);
    window.addEventListener("keydown", listener, true);
    return () => window.removeEventListener("keydown", listener, true);
  }, []);

  const order = new Map(entries.map((entry, at) => [entry.action, at]));
  return (
    <div
      ref={root}
      role="menu"
      aria-label={bulk ? `Actions for ${itemCount(bulk.length)}` : `Actions for ${shot.fileName}`}
      aria-activedescendant={
        renaming || typingTag
          ? undefined
          : tagsOpen && tagActive >= 0
            ? `shot-menu-tag-${tagActive}`
            : `shot-menu-${entries[active]?.action}`
      }
      tabIndex={-1}
      className={`shot-menu${position.ready ? " is-ready" : ""}`}
      style={{ left: position.left, top: position.top }}
      onContextMenu={(event) => event.preventDefault()}
      onMouseMove={(event) => {
        pointer.current = { x: event.clientX, y: event.clientY };
      }}
    >
      <div className="shot-menu-head" aria-hidden="true">
        <span className={`shot-menu-thumb${isRecording(shot) ? " is-recording" : ""}${bulk ? " is-stack" : ""}`}>
          {preview}
          {bulk && <span className="shot-menu-count">{bulk.length}</span>}
        </span>
        <span className="shot-menu-title">
          <span className="shot-menu-name">{bulk ? `${itemCount(bulk.length)} selected` : shot.windowTitle || shot.fileName}</span>
          <span className="shot-menu-meta">{bulk ? bulkMeta(bulk) : headerMeta(shot)}</span>
        </span>
      </div>
      <div ref={list} className="shot-menu-list" role="none" onScroll={() => tagsOpen && placeTags()}>
      {rows.map((row, rowIndex) => {
        if (row === "separator") return <div key={`sep-${rowIndex}`} role="separator" className="shot-menu-sep" />;
        if (row.action === "rename" && draft !== null) {
          return (
            <div key="rename" className="shot-menu-rename" role="none">
              <div className={`shot-menu-rename-row${renameError ? " is-invalid" : ""}`}>
                {row.icon}
                <input
                  ref={nameField}
                  className="shot-menu-rename-input"
                  aria-label="New name"
                  aria-invalid={renameError ? true : undefined}
                  aria-describedby={renameError ? "shot-menu-rename-error" : undefined}
                  value={draft}
                  disabled={saving}
                  spellCheck={false}
                  autoComplete="off"
                  onChange={(event) => {
                    setDraft(event.target.value);
                    setRenameError(null);
                  }}
                />
                {extension && <span className="shot-menu-rename-ext">{extension}</span>}
              </div>
              {renameError && (
                <div id="shot-menu-rename-error" className="shot-menu-rename-error" role="alert">
                  {renameError}
                </div>
              )}
            </div>
          );
        }
        const mine = order.get(row.action) ?? 0;
        const confirming = armed === row.action;
        const expanded = row.submenu && tagsOpen;
        return (
          <div
            key={row.action}
            ref={row.submenu ? tagsItem : undefined}
            id={`shot-menu-${row.action}`}
            role="menuitem"
            aria-haspopup={row.submenu ? "menu" : undefined}
            aria-expanded={row.submenu ? tagsOpen : undefined}
            className={`shot-menu-item${mine === active ? " is-active" : ""}${row.danger ? " is-danger" : ""}${confirming ? " is-confirming" : ""}${expanded ? " is-expanded" : ""}`}
            onMouseEnter={(event) => {
              if (pointerStayed(event)) return;
              setActive(mine);
              if (armed && armed !== row.action) setArmed(null);
              if (row.submenu && !renaming) openTags(-1);
              else if (!row.submenu && tagsOpen && !typingTag) closeTags();
            }}
            onClick={() => run(row)}
          >
            {row.icon}
            <span className="shot-menu-label">{confirming ? row.confirm : row.label}</span>
            {row.submenu && (
              <span className="shot-menu-more">
                <ChevronRightIcon />
              </span>
            )}
          </div>
        );
      })}
      </div>
      {tagRows && (
        <div
          ref={submenu}
          role="menu"
          aria-label="Tags"
          className={`shot-menu shot-menu-sub is-ready${subPosition.left ? " is-left" : ""}`}
          style={{ top: subPosition.top }}
        >
          {tagRows.map((tag, index) => {
            const checked = tagState(tag);
            return (
              <div
                key={tag.toLowerCase()}
                id={`shot-menu-tag-${index}`}
                role="menuitemcheckbox"
                aria-checked={checked}
                className={`shot-menu-item${index === tagActive ? " is-active" : ""}`}
                onMouseEnter={() => setTagActive(index)}
                onClick={() => runTag(index)}
              >
                <span className="shot-menu-check">
                  {checked === "true" && <CheckIcon />}
                  {checked === "mixed" && <span className="shot-menu-mixed" aria-hidden="true" />}
                </span>
                <span className="shot-menu-label">{tag}</span>
              </div>
            );
          })}
          {tagRows.length > 0 && <div role="separator" className="shot-menu-sep" />}
          {!typingTag ? (
            <div
              id={`shot-menu-tag-${tagRows.length}`}
              role="menuitem"
              className={`shot-menu-item${tagActive === tagRows.length ? " is-active" : ""}`}
              onMouseEnter={() => setTagActive(tagRows.length)}
              onClick={startNewTag}
            >
              <PlusIcon />
              <span className="shot-menu-label">New tag…</span>
            </div>
          ) : (
            <div className="shot-menu-rename" role="none">
              <div className="shot-menu-rename-row">
                <TagIcon />
                <input
                  ref={tagField}
                  className="shot-menu-rename-input"
                  aria-label="New tag"
                  placeholder="Tag name"
                  value={tagDraft ?? ""}
                  spellCheck={false}
                  autoComplete="off"
                  onChange={(event) => setTagDraft(event.target.value)}
                />
              </div>
            </div>
          )}
          {tagError && (
            <div className="shot-menu-rename-error" role="alert">
              {tagError}
            </div>
          )}
        </div>
      )}
    </div>
  );
}
