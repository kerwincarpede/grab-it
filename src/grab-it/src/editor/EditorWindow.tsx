import { Fragment, memo, useCallback, useEffect, useMemo, useRef, useState, type MouseEvent as ReactMouseEvent, type RefObject } from "react";
import type Konva from "konva";
import { Circle, Group, Image as KonvaImage, Layer, Line, Rect as KonvaRect, Stage, Transformer } from "react-konva";
import { flushSync } from "react-dom";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { chooseExportFile } from "../app/exportDialog";
import "./editor.css";
import { getEditorPreferences, getSettings, MAX_BACKDROP_PRESETS, MAX_FAVORITE_COLORS, onSettingsChanged, setBackdropPresets, setFavoriteColors } from "../settings/api";
import { isMacPlatform } from "../settings/accelerator";
import { shortcutLabel } from "../hub/keys";
import Loupe from "../overlay/Loupe";
import {
  addClipboardImage,
  addImageFile,
  chooseBackdropImage,
  copyImage,
  editorFaces,
  editorImage,
  editorStep,
  editorWords,
  exportImage,
  pinImage,
  saveBackdropPresetImage,
  type Neighbour,
} from "./api";
import { settleFocus } from "../app/closing";
import { closeToOpener } from "../app/escape";
import { shortcutDigit, shortcutKey } from "../app/shortcutKey";
import BackdropPanel from "./BackdropPanel";
import AiAnnotatePanel from "./AiAnnotatePanel";
import { applySuggestions, pendingSuggestions, requestAnnotations, suggestedMessage, suggestionShapes, type PendingSuggestion } from "./aiAnnotate";
import { SparkleIcon } from "../library/icons";
import { openMain } from "../app/api";
import { defaultTailOffset } from "./callout";
import { copyShotText, hasShotText, textCopied, watchShotText, type OcrLine, type ShotText } from "../library/api";
import { capturePixel, pixelColor } from "./eyedropper";
import { blursFor, findDetails, findWord, privateReport, wordAt } from "./redact";
import { imageEdges, NO_EDGES, orientEdges, type Edges } from "./edges";
import { bandReach, fitToBand, imageTextBand } from "./textBand";
import { coverChanged, coverStrength, imageTextHeight } from "./cover";
import {
  cutAnnotations,
  takesWholeCrop,
  cutFromStrip,
  hasCutGaps,
  joinedImage,
  joinedSize,
  pointBeforeCuts,
  rectsThroughCuts,
  restoreStrips,
  validCuts,
  stripBox,
  type CaptureImage,
  type StripDirection,
} from "./cut";
import {
  backdropLayout,
  backdropPaint,
  blurArea,
  blurredBackdrop,
  coverCrop,
  exportTarget,
  fallbackScale,
  flatten,
  measureBorders,
  exportArea,
  reachesPast,
  roundedRectPath,
  ROUNDED,
  roundedClip,
  drawPictures,
  shadowPlate,
  shadowShift,
  type ExportFormat,
  type PaintLayer,
  type View,
} from "./flatten";
import {
  BackdropIcon,
  ChevronDownIcon,
  ChevronLeftIcon,
  ChevronRightIcon,
  CopyIcon,
  CopyTextIcon,
  CropResetIcon,
  ExportIcon,
  MoreIcon,
  PrivateIcon,
  EyedropperIcon,
  FillIcon,
  FitCanvasIcon,
  FitIcon,
  FlipHorizontalIcon,
  FlipVerticalIcon,
  PinIcon,
  PointerIcon,
  RedoIcon,
  ResizeIcon,
  RestoreStripsIcon,
  RotateLeftIcon,
  RotateRightIcon,
  TextBackgroundIcon,
  ToolIcon,
  TrashIcon,
  UndoIcon,
  BringForwardIcon,
  BringToFrontIcon,
  SendBackwardIcon,
  SendToBackIcon,
  ZoomInIcon,
  ZoomOutIcon,
} from "./icons";
import {
  BACKDROP_FILLS,
  COLORS,
  CROP_ASPECTS,
  HIGHLIGHTER_COLOR,
  sameBackdrop,
  TOOLS,
  sizeFor,
  toPixels,
  toPoints,
  widthFor,
  widthKind,
  type Annotations,
  type Backdrop,
  type BlurMode,
  type CalloutShape,
  type CropAspect,
  type CutEdge,
  type LineShape,
  type MagnifyShape,
  type Point,
  type PointerLook,
  type Rect,
  type Shape,
  type Style,
  type TextLook,
  type TextShape,
  type Tool,
  type Widths,
  cropInside,
  DEFAULT_PIXEL_SIZE,
  isGrown,
} from "./model";
import {
  displaySize,
  flip,
  groupTransform,
  isIdentity,
  keepTextCorners,
  lineHeightFields,
  orientationOf,
  orientedCanvas,
  orientRect,
  rotate,
  scaledSize,
  shownTextCorner,
  textCorner,
  toCapture,
  toCaptureDelta,
  toDisplay,
  withOrientation,
  withScale,
  type Orientation,
} from "./orient";
import {
  canSaveFavorite,
  DEFAULT_CHOICES,
  parseBackdropPresets,
  parseFavoriteColors,
  presetName,
  type EditorChoices,
  type SavedBackdrop,
} from "./preferences";
import {
  builtInImage,
  changePointerLook,
  movePointer,
  pointerInside,
  POINTER_ID,
  POINTER_LOOKS,
  pointerBox,
  pointerImageSource,
  pointerSprite,
  pointerState,
  showPointer,
  transformPointer,
  withPointer,
} from "./pointer";
import ResizePanel from "./ResizePanel";
import ShapeInside from "./ShapeInside";
import ShapeNode from "./ShapeNode";
import SpotlightDim from "./SpotlightDim";
import CaptureNode from "./CaptureNode";
import StampPicker from "./StampPicker";
import { DEFAULT_STAMP, KEYCAP, KEYCAP_FONT, MAX_KEYCAP_LABEL, pickId, stampBox, takesColor } from "./stamps";
import ToolWheel from "./ToolWheel";
import {
  addShape,
  ALL_ANCHORS,
  ALL_SIDES,
  anchorSides,
  anchorsFor,
  beginShape,
  bendLine,
  blurMode,
  clampWheel,
  colorForKey,
  CORNER_ANCHORS,
  cropAspectRatio,
  cropBox,
  cropDragRatio,
  cropToCapture,
  curveMidpoint,
  CROP_SNAP_PX,
  deleteShape,
  dragShape,
  DUPLICATE_OFFSET,
  imageAt,
  imageBeside,
  keepsRatio,
  finishShape,
  fitCropToRatio,
  hasLineHandles,
  highlighterPreset,
  holdCropSides,
  MIN_SIZE,
  modifierTool,
  moveCrop,
  moveLineEnd,
  nearestLine,
  normalizeRect,
  needsLabel,
  newId,
  nudgeDelta,
  pickedStamp,
  placeStamp,
  releaseRestores,
  replaceShape,
  resizeCrop,
  snapAngle,
  snapCropDrag,
  snapCropEdges,
  spotlightDim,
  stepNumbers,
  stepStrokeWidth,
  straightenPath,
  turnsOver,
  STRAIGHTEN_SNAP,
  textLook,
  textLookFields,
  textLookStyle,
  transformShape,
  withCaptureBorders,
  type NodeTransform,
  type Placing,
} from "./tools";
import { middleOf, neighbourId, resizeShape, seenPart, shapeIn, stepCropSize } from "./keyDraw";
import { useAnnotations } from "./useAnnotations";
import { useEditorPreferences } from "./useEditorPreferences";
import { useBackdropImage } from "./useBackdropImage";
import { loadAssetImage, useAssetImages } from "./useAssetImages";
import { useStampImages } from "./useStampImage";
import WidthControl from "./WidthControl";
import Outside from "./Outside";
import { beginSetMove, shiftSet, type SetMove } from "./moveSet";
import { docCanvas, drawnBox, fitMargin, isOutside, leaves, pictureIn, reachesOut, withFitCanvas } from "./canvas";
import Fold, { FoldPanel, FoldValue } from "./Fold";
import { barLayout } from "./barLayout";
import { useFold, useWindowWidth } from "./useFold";
import { useStable } from "./useStable";
import { useSpotlightDim } from "./useSpotlightDim";
import TextDraftBox from "./TextDraftBox";
import { type DraftLook } from "./draftStyle";
import ExtraButton from "./ExtraButton";
import {
  deleteShapes,
  dragShapes,
  duplicateShapes,
  grow,
  insides,
  isOutline,
  moveToEnd,
  nodeOrigin,
  nudgeShapes,
  reorderShapes,
  restyleShapes,
  outlineBox,
  shapeBox,
  shapesIn,
  sharedType,
  toggled,
} from "./selection";
import { fitView, handleGap, hitBandAt, panBy, wheelGesture, wheelZoom, zoomAt, ZOOM_STEP, type WheelGesture } from "./view";
import ArrowStylePicker from "./ArrowStylePicker";
import { arrowStyle, bendElbow, elbowMidpoint, isElbow, type ArrowStyle } from "./arrowStyles";

const IS_MAC = isMacPlatform();
const MESSAGE_MS = 4000;
const WARNING_MS = 15000;
const BLUR_MODES: { mode: BlurMode; label: string }[] = [
  { mode: "pixelate", label: "Pixelate" },
  { mode: "blur", label: "Smooth" },
  { mode: "solid", label: "Solid" },
];
const TEXT_LOOKS: { look: TextLook; label: string; title: string }[] = [
  { look: "plain", label: "Plain", title: "Plain text" },
  { look: "pill", label: "Pill", title: "Text on a coloured pill" },
  { look: "outline", label: "Outline", title: "Text with a contrasting outline" },
  { look: "shadow", label: "Shadow", title: "Text with a soft drop shadow" },
];
const WIDTH_SCROLL_STEP = 40;
const NUDGE_RUN_MS = 1000;
const ignore = () => undefined;
const errorText = (err: unknown) => String(err instanceof Error ? err.message : err);
const STRIP_DIRECTIONS: { direction: StripDirection; label: string }[] = [
  { direction: "horizontal", label: "Horizontal" },
  { direction: "vertical", label: "Vertical" },
];
const CUT_EDGES: { edge: CutEdge; label: string }[] = [
  { edge: "straight", label: "Straight" },
  { edge: "zigzag", label: "Zigzag" },
  { edge: "torn", label: "Torn" },
];
const COLOURLESS = new Set<Tool | Shape["type"]>(["crop", "cut", "blur", "spotlight", "image", "pan"]);
const DROP_FAN = 24;
const fileNameOf = (path: string) => path.split(/[\\/]/).pop() || path;
const CROP_BOX = "crop-box";

interface TextDraft {
  id?: string;
  at: Point;
  value: string;
  tail?: Point;
  keycap?: Point;
}

const CALLOUT_CLICK_PX = 4;

const DRAGGED_OUT = new Set<Tool>(["arrow", "line", "rect", "ellipse", "freehand", "highlighter", "blur", "magnify", "spotlight", "callout"]);

const FINISHING = ["pointerdown", "click", "keydown", "wheel"] as const;

const REDRAWN = new Set<Shape["type"]>(["magnify", "spotlight"]);

const LEFT_OUT = new Set<Shape["type"]>(["blur", "spotlight", "image"]);

const HINT_MS = 12000;

const TYPING_HINT = "Enter finishes, Shift+Enter adds a line";

type CanvasKeys = "off" | "ready" | "on";

const KEY_HINT = `Arrow keys move it, ${IS_MAC ? "⌥" : "Alt"} with arrow keys resizes it`;
const MOUSE_ONLY = new Set<Tool>(["freehand", "cut"]);
const KEY_DRAWN_SHARE = 1 / 3;
const KEY_CROP_SHARE = 0.8;
const toolLabel = (of: Tool | Shape["type"]) => TOOLS.find((entry) => entry.tool === of)?.label ?? "Image";

interface EdgePress {
  id: string;
  at: Point | null;
  before: string[] | null;
}

const FOLLOWED = new Set<Shape["type"]>(["magnify", "callout", "spotlight"]);

const ROTATION_SNAPS = Array.from({ length: 24 }, (_, i) => i * 15);

function shapePoints(shape: Shape, fallback: number, scale: number): number {
  switch (shape.type) {
    case "text":
    case "callout":
      return toPoints(shape.fontSize, scale);
    case "step":
      return toPoints(shape.radius, scale);
    case "stamp":
      return toPoints(shape.size, scale);
    case "blur":
      return toPoints(shape.pixelSize, scale);
    case "highlighter":
      return highlighterPreset(shape, scale);
    default:
      return "strokeWidth" in shape ? toPoints(shape.strokeWidth, scale) : fallback;
  }
}

const WIDTH_FIELDS: Record<NonNullable<ReturnType<typeof widthKind>>["preview"], keyof Style> = {
  stroke: "strokeWidth",
  text: "fontSize",
  step: "stepRadius",
  stamp: "stampSize",
  strength: "blurStrength",
};

function useCaptureImage(ready: boolean) {
  const [image, setImage] = useState<HTMLImageElement | null>(null);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    if (!ready) return;
    let url: string | null = null;
    let cancelled = false;
    editorImage()
      .then((bytes) => {
        if (cancelled) return;
        url = URL.createObjectURL(new Blob([bytes], { type: "image/png" }));
        const img = new Image();
        img.onload = () => !cancelled && setImage(img);
        img.onerror = () => !cancelled && setError("Could not load the capture.");
        img.src = url;
      })
      .catch((err: unknown) => !cancelled && setError(String(err)));
    return () => {
      cancelled = true;
      if (url) URL.revokeObjectURL(url);
    };
  }, [ready]);
  return { image, error };
}

function usePointerImage(src: string | null) {
  const [loaded, setLoaded] = useState<{ src: string; image: HTMLImageElement } | null>(null);
  useEffect(() => {
    if (!src) return;
    let cancelled = false;
    const img = new Image();
    img.onload = () => !cancelled && setLoaded({ src, image: img });
    img.src = src;
    return () => {
      cancelled = true;
    };
  }, [src]);
  return src && loaded?.src === src ? loaded.image : null;
}

const LOOK_LABELS: Record<PointerLook, string> = { arrow: "Arrow", hand: "Hand", text: "Text" };

const PaintNode = memo(function PaintNode({
  layer,
  bounds,
  blurred,
  image,
}: {
  layer: PaintLayer;
  bounds: Rect;
  blurred: { canvas: HTMLCanvasElement; crop: Rect } | null;
  image: HTMLImageElement | null;
}) {
  switch (layer.kind) {
    case "solid":
      return <KonvaRect name="backdrop-fill" {...bounds} fill={layer.color} />;
    case "linear":
      return (
        <KonvaRect
          name="backdrop-fill"
          {...bounds}
          fillLinearGradientStartPoint={layer.start}
          fillLinearGradientEndPoint={layer.end}
          fillLinearGradientColorStops={layer.stops}
        />
      );
    case "radial":
      return (
        <KonvaRect
          name="backdrop-fill"
          {...bounds}
          fillRadialGradientStartPoint={layer.center}
          fillRadialGradientEndPoint={layer.center}
          fillRadialGradientStartRadius={0}
          fillRadialGradientEndRadius={layer.radius}
          fillRadialGradientColorStops={layer.stops}
        />
      );
    case "blurred":
      return blurred ? <KonvaImage name="backdrop-blurred" image={blurred.canvas} crop={blurred.crop} {...bounds} /> : null;
    case "image":
      return image ? (
        <KonvaImage
          name="backdrop-image"
          image={image}
          crop={coverCrop({ x: 0, y: 0, width: image.width, height: image.height }, bounds)}
          {...bounds}
        />
      ) : null;
  }
});

function useSize(ref: RefObject<HTMLDivElement | null>) {
  const [size, setSize] = useState({ width: 800, height: 600 });
  useEffect(() => {
    const element = ref.current;
    if (!element) return;
    const measure = () => {
      if (element.clientWidth > 0 && element.clientHeight > 0) {
        setSize({ width: element.clientWidth, height: element.clientHeight });
      }
    };
    if (typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(measure);
    observer.observe(element);
    return () => observer.disconnect();
  }, [ref]);
  return size;
}

const CONTROL_INPUTS = new Set(["range", "color", "checkbox", "radio", "button"]);
const isControl = (target: EventTarget | null) => target instanceof HTMLInputElement && CONTROL_INPUTS.has(target.type);
const isTyping = (target: EventTarget | null) =>
  target instanceof HTMLElement &&
  ((target.tagName === "INPUT" && !isControl(target)) || target.tagName === "TEXTAREA" || target.isContentEditable);

const isButton = (target: EventTarget | null) => target instanceof Element && target.closest("button, select, summary, a[href]") !== null;

const STEP_MODIFIER = IS_MAC ? "⌥ " : "Alt+";
const keys = (accelerator: string) => shortcutLabel(accelerator.replace("Mod", IS_MAC ? "Cmd" : "Ctrl"), IS_MAC);
const REDO_KEYS = keys(IS_MAC ? "Shift+Mod+Z" : "Mod+Shift+Z");
const ORDER_KEYS = IS_MAC ? "Alt+Mod" : "Mod+Alt";
const ALL_ORDER_KEYS = IS_MAC ? "Alt+Shift+Mod" : "Mod+Alt+Shift";

function hitTarget(target: Konva.Node): { annotation: Konva.Node | null; handle: boolean; crop: Konva.Node | null } {
  for (let node: Konva.Node | null = target; node; node = node.getParent()) {
    if (node.hasName("annotation")) return { annotation: node, handle: false, crop: null };
    if (node.getClassName() === "Transformer" || node.hasName(LINE_HANDLE)) return { annotation: null, handle: true, crop: null };
    if (node.hasName(CROP_BOX)) return { annotation: null, handle: false, crop: node };
  }
  return { annotation: null, handle: false, crop: null };
}

function scaledBox(node: Konva.Node): Rect {
  return { x: node.x(), y: node.y(), width: node.width() * node.scaleX(), height: node.height() * node.scaleY() };
}

const LINE_HANDLE = "line-handle";
const LINE_HANDLE_RADIUS = 6;
const HANDLE_COLOR = "rgb(0, 161, 255)";
const OUTLINE_GAP = 3;
const NO_SNAPS: number[] = [];

function LineHandles({
  shape,
  base,
  scale,
  onPreview,
  onCommit,
}: {
  shape: LineShape;
  base: LineShape;
  scale: number;
  onPreview: (shape: LineShape) => void;
  onCommit: (shape: LineShape) => void;
}) {
  const places: Record<string, (line: LineShape) => Point> = {
    start: (line) => ({ x: line.points[0], y: line.points[1] }),
    end: (line) => ({ x: line.points[2], y: line.points[3] }),
    bend: (line) => isElbow(line) ? elbowMidpoint(line) : curveMidpoint(line),
  };
  const handle = (key: string, fill: string, update: (to: Point, shift: boolean) => LineShape) => {
    const at = places[key](shape);
    const apply = (event: Konva.KonvaEventObject<DragEvent>) => {
      const next = update(event.target.position(), event.evt.shiftKey);
      event.target.position(places[key](next));
      return next;
    };
    return (
      <Circle
        key={key}
        name={`${LINE_HANDLE} ${LINE_HANDLE}-${key}`}
        x={at.x}
        y={at.y}
        radius={LINE_HANDLE_RADIUS / scale}
        fill={fill}
        stroke={HANDLE_COLOR}
        strokeWidth={1.5 / scale}
        draggable
        onDragMove={(event: Konva.KonvaEventObject<DragEvent>) => onPreview(apply(event))}
        onDragEnd={(event: Konva.KonvaEventObject<DragEvent>) => {
          event.cancelBubble = true;
          onCommit(apply(event));
        }}
      />
    );
  };
  const otherEnd = (end: 0 | 1): Point => (end === 0 ? { x: base.points[2], y: base.points[3] } : { x: base.points[0], y: base.points[1] });
  const moveEnd = (end: 0 | 1) => (to: Point, shift: boolean) => moveLineEnd(base, end, shift ? snapAngle(otherEnd(end), to) : to);
  return (
    <>
      {handle("start", "#ffffff", moveEnd(0))}
      {handle("end", "#ffffff", moveEnd(1))}
      {handle("bend", HANDLE_COLOR, (to) => isElbow(base) ? bendElbow(base, to) : bendLine(base, to, STRAIGHTEN_SNAP / scale))}
    </>
  );
}

interface ToolHold {
  key: string;
  previous: Tool;
  downAt: number;
  used: boolean;
}

export default function EditorWindow() {
  const [capture, setCapture] = useState(0);
  const moved = useCallback(() => setCapture((count) => count + 1), []);
  return <CaptureEditor key={capture} onMoved={moved} />;
}

function CaptureEditor({ onMoved }: { onMoved: () => void }) {
  const finishEdits = useRef<() => void>(ignore);
  const annotations = useAnnotations(finishEdits);
  const { doc: storedDoc, commit: commitDoc, preview: previewDoc, settle, adopt, info, undo: undoDoc, redo: redoDoc, freeze, thaw } = annotations;
  const { image: capture, error: imageError } = useCaptureImage(info !== null);
  const doc = useMemo(() => {
    if (!capture) return storedDoc;
    const cuts = validCuts(capture, storedDoc.cuts);
    const crop = storedDoc.crop ? cropInside(storedDoc.crop, docCanvas(joinedSize(capture, cuts), storedDoc)) : storedDoc.crop;
    const cutsFit = cuts.length === (storedDoc.cuts?.length ?? 0);
    return cutsFit && crop === storedDoc.crop ? storedDoc : { ...storedDoc, ...(cutsFit ? {} : { cuts }), crop };
  }, [capture, storedDoc]);
  const image = useMemo<CaptureImage | null>(() => (capture ? joinedImage(capture, doc.cuts) : null), [capture, doc.cuts]);
  const seeThrough = hasCutGaps(doc.cuts);
  const container = useRef<HTMLDivElement>(null);
  const size = useSize(container);
  const stageRef = useRef<Konva.Stage>(null);
  const contentRef = useRef<Konva.Layer>(null);
  const transformerRef = useRef<Konva.Transformer>(null);
  const cropBoxRef = useRef<Konva.Rect>(null);
  const cropTransformerRef = useRef<Konva.Transformer>(null);
  const backdropRef = useRef<HTMLDivElement>(null);
  const moreRef = useRef<HTMLDivElement>(null);

  const [view, setView] = useState<View | null>(null);
  const [tool, setTool] = useState<Tool>(DEFAULT_CHOICES.tool);
  const [style, setStyle] = useState<Omit<Style, "strokeWidth">>(DEFAULT_CHOICES.style);
  const [highlighterColor, setHighlighterColor] = useState<string | undefined>(DEFAULT_CHOICES.highlighterColor);
  const [nextArrowStyle, setNextArrowStyle] = useState<ArrowStyle>("classic");
  const [widths, setWidths] = useState<Widths>(DEFAULT_CHOICES.widths);
  const [picked, setPicked] = useState<string[]>([]);
  const setSelectedId = useCallback((id: string | null) => setPicked(id === null ? [] : [id]), []);
  const pickedIds = useMemo(() => {
    const present = new Set(doc.shapes.map((shape) => shape.id));
    return picked.filter((id) => id === POINTER_ID || present.has(id));
  }, [picked, doc.shapes]);
  const selectedId = pickedIds.length === 1 ? pickedIds[0] : null;
  const soloOnRelease = useRef<string | null>(null);
  const [marquee, setMarquee] = useState<{ start: Point; end: Point; add: boolean } | null>(null);
  const [draggedBy, setDraggedBy] = useState<{ lead: string | null; by: Point } | null>(null);
  const [draft, setDraft] = useState<Shape | null>(null);
  const [bending, setBending] = useState<LineShape | null>(null);
  const [spotting, setSpotting] = useState<MagnifyShape | null>(null);
  const [tailing, setTailing] = useState<CalloutShape | null>(null);
  const [calloutDrag, setCalloutDrag] = useState<{ tip: Point; start: Point; end: Point } | null>(null);
  const [moving, setMoving] = useState<{ id: string; transform: NodeTransform } | null>(null);
  const [cropDrag, setCropDrag] = useState<{ start: Point; end: Point; square: boolean; snap: boolean } | null>(null);
  const [cropAspect, setCropAspect] = useState<CropAspect>("free");
  const [cropEdit, setCropEdit] = useState<Rect | null>(null);
  const [cutDirection, setCutDirection] = useState<StripDirection>("horizontal");
  const [cutEdge, setCutEdge] = useState<CutEdge>("straight");
  const [cutDrag, setCutDrag] = useState<{ start: number; end: number; snap: boolean } | null>(null);
  const cropEditRef = useRef<Rect | null>(null);
  const [textDraft, setTextDraft] = useState<TextDraft | null>(null);
  const [spaceHeld, setSpaceHeld] = useState(false);
  const [shiftHeld, setShiftHeld] = useState(false);
  const [notice, setNotice] = useState<{ text: string; detail?: string; ms?: number } | null>(null);
  const message = notice?.text ?? null;
  const setMessage = useCallback((text: string, detail?: string) => setNotice({ text, detail }), []);
  const [privateFor, setPrivateFor] = useState<{ path: string | null; ids: string[] } | null>(null);
  const [findingPrivate, setFindingPrivate] = useState(false);
  const [aiOff, setAiOff] = useState(true);
  const [aiPrompt, setAiPrompt] = useState("");
  const [aiBusy, setAiBusy] = useState(false);
  const [aiNeedsProvider, setAiNeedsProvider] = useState(false);
  const [aiMessage, setAiMessage] = useState<string | null>(null);
  const [aiSuggestions, setAiSuggestions] = useState<{ path: string | null; pending: PendingSuggestion[] } | null>(null);
  const aiRequest = useRef(0);
  const [storedFor, setStoredFor] = useState<{ path: string; id: number; text: ShotText } | null>(null);
  const [panel, setPanel] = useState<"backdrop" | "more" | "resize" | "look" | "ai" | null>(null);
  const togglePanel = (which: Exclude<typeof panel, null>) => setPanel((now) => (now === which ? null : which));
  const [lastBackdrop, setLastBackdrop] = useState<Backdrop | null>(DEFAULT_CHOICES.backdrop);
  const [autoBackdrop, setAutoBackdrop] = useState<Backdrop | null>(null);
  const [presets, setPresets] = useState<SavedBackdrop[] | null>(null);
  const presetsRef = useRef<SavedBackdrop[] | null>(null);
  const presetsQueue = useRef<Promise<void>>(Promise.resolve());
  const [favorites, setFavorites] = useState<string[] | null>(null);
  const favoritesRef = useRef<string[] | null>(null);
  const favoritesQueue = useRef<Promise<void>>(Promise.resolve());
  const [eyedropper, setEyedropper] = useState(false);
  const [dropperAt, setDropperAt] = useState<{ pointer: Point; pixel: Point } | null>(null);
  const autoApplied = useRef(false);
  const [pointerByDefault, setPointerByDefault] = useState(false);
  const [wheelAt, setWheelAt] = useState<Point | null>(null);
  const hold = useRef<ToolHold | null>(null);
  const swallowDown = useRef(false);
  const suppressedDrag = useRef<{ node: Konva.Node; draggable: boolean } | null>(null);
  const widthScroll = useRef(0);
  const gesture = useRef<WheelGesture | null>(null);
  const nudgeRun = useRef<number | null>(null);
  const nudgedFrom = useRef<Annotations | null>(null);
  const canvasKeys = useRef<CanvasKeys>("off");
  const setMove = useRef<SetMove | null>(null);
  const outlinesRef = useRef<Konva.Group>(null);
  const railRef = useRef<HTMLDivElement>(null);
  const [hintSeen, setHintSeen] = useState(false);
  const edgePress = useRef<EdgePress | null>(null);
  const draftRef = useRef<Konva.Layer>(null);

  const restoreChoices = useCallback((choices: EditorChoices) => {
    setTool(choices.tool);
    setStyle(choices.style);
    setHighlighterColor(choices.highlighterColor);
    setWidths(choices.widths);
    setLastBackdrop(choices.backdrop);
    if (choices.autoBackdrop && choices.backdrop) setAutoBackdrop(choices.backdrop);
    setPointerByDefault(choices.showPointer === true);
    presetsRef.current = choices.backdropPresets ?? [];
    setPresets(presetsRef.current);
    favoritesRef.current = choices.favoriteColors ?? [];
    setFavorites(favoritesRef.current);
  }, []);
  const choices = useMemo(
    () => ({ tool, style, ...(highlighterColor ? { highlighterColor } : {}), widths, backdrop: lastBackdrop }),
    [tool, style, highlighterColor, widths, lastBackdrop],
  );
  useEditorPreferences(choices, restoreChoices);

  useEffect(() => {
    if (autoApplied.current || !autoBackdrop || !info) return;
    autoApplied.current = true;
    if (info.annotations !== null && info.annotations !== undefined) return;
    if (annotations.canUndo || doc.backdrop) return;
    adopt({ ...doc, backdrop: autoBackdrop });
  }, [autoBackdrop, info, annotations.canUndo, doc, adopt]);

  const docRef = useRef(doc);
  useEffect(() => {
    docRef.current = doc;
  }, [doc]);
  const commit = useCallback(
    (next: Annotations) => {
      if (next !== docRef.current) commitDoc(next);
    },
    [commitDoc],
  );
  const endSetMove = useCallback(() => {
    const move = setMove.current;
    if (!move) return null;
    const { by } = move;
    shiftSet(move, { x: 0, y: 0 });
    outlinesRef.current?.position({ x: 0, y: 0 });
    setMove.current = null;
    setDraggedBy(null);
    return { ids: move.ids, by };
  }, []);
  const coverMoved = useCallback(
    (from: Annotations, to: Annotations, picked = 0) => (image ? coverChanged(from, to, (rect) => imageTextHeight(image, rect), picked) : to),
    [image],
  );
  const endNudges = useCallback(() => {
    if (nudgeRun.current === null) return;
    window.clearTimeout(nudgeRun.current);
    nudgeRun.current = null;
    const from = nudgedFrom.current ?? docRef.current;
    nudgedFrom.current = null;
    const move = endSetMove();
    if (move) {
      commit(coverMoved(docRef.current, nudgeShapes(docRef.current, move.ids, move.by)));
      return;
    }
    const next = coverMoved(from, docRef.current);
    if (next !== docRef.current) previewDoc(next);
    settle();
  }, [settle, commit, previewDoc, endSetMove, coverMoved]);
  useEffect(() => {
    finishEdits.current = () => flushSync(endNudges);
  }, [endNudges, finishEdits]);
  useEffect(() => {
    const finish = (event: Event) => {
      if (nudgeRun.current === null) return;
      if (event instanceof KeyboardEvent && (event.key === "Shift" || (nudgeDelta(event.key, false) && !event.ctrlKey && !event.metaKey))) return;
      flushSync(endNudges);
      contentRef.current?.drawHit();
    };
    for (const type of FINISHING) window.addEventListener(type, finish, true);
    return () => {
      for (const type of FINISHING) window.removeEventListener(type, finish, true);
    };
  }, [endNudges]);
  useEffect(() => endNudges, [picked, endNudges]);
  const setCanvasKeys = useCallback((next: CanvasKeys) => {
    canvasKeys.current = next;
    container.current?.toggleAttribute("data-keys", next === "on");
  }, []);
  useEffect(() => {
    const onTab = (event: KeyboardEvent) => {
      if (event.key === "Tab") setCanvasKeys("on");
    };
    const onPress = () => setCanvasKeys("off");
    window.addEventListener("keydown", onTab, true);
    window.addEventListener("pointerdown", onPress, true);
    return () => {
      window.removeEventListener("keydown", onTab, true);
      window.removeEventListener("pointerdown", onPress, true);
    };
  }, [setCanvasKeys]);
  const typingOnCanvas = textDraft !== null;
  useEffect(() => {
    if (!typingOnCanvas && canvasKeys.current === "on" && document.activeElement === document.body) container.current?.focus({ preventScroll: true });
  }, [typingOnCanvas]);
  const preview = useCallback(
    (next: Annotations) => {
      endNudges();
      if (next !== docRef.current) previewDoc(next);
    },
    [previewDoc, endNudges],
  );

  const captureScale = info?.scaleFactor && info.scaleFactor > 0 ? info.scaleFactor : fallbackScale();
  const drawnSize = useCallback((of: Tool) => sizeFor(widths, of, captureScale), [widths, captureScale]);
  const drawStyle = (drawWith: Tool): Style => ({
    ...style,
    color: drawWith === "highlighter" ? (highlighterColor ?? HIGHLIGHTER_COLOR) : style.color,
    strokeWidth: drawnSize(drawWith),
    captureScale,
    arrowStyle: nextArrowStyle,
    fontSize: drawnSize("text"),
    stepRadius: drawnSize("step"),
    stampSize: drawnSize("stamp"),
    blurStrength: Math.round(drawnSize("blur")),
  });

  const imageSize = useMemo(() => (image ? { width: image.width, height: image.height } : null), [image]);
  const { shapes: docShapes, fitCanvas, rotation: docRotation } = doc;
  const canvas = useMemo(
    () => (imageSize ? docCanvas(imageSize, { shapes: docShapes, fitCanvas, rotation: docRotation }) : null),
    [imageSize, docShapes, fitCanvas, docRotation],
  );
  const picture = useMemo(
    () => (imageSize && canvas ? pictureIn(imageSize, { shapes: docShapes, fitCanvas, crop: doc.crop }, canvas) : null),
    [imageSize, canvas, docShapes, fitCanvas, doc.crop],
  );
  const grown = Boolean(canvas && imageSize && isGrown(canvas, imageSize));
  const { images: stampImages, ready: stampsReady } = useStampImages(doc.shapes);
  const { images: assetImages, seed: seedAssetImage, ready: assetsReady } = useAssetImages(doc.shapes);
  const canvasRef = useRef(canvas);
  useEffect(() => {
    canvasRef.current = canvas;
  }, [canvas]);
  const orientation = useMemo<Orientation>(() => orientationOf(doc), [doc]);
  const { rotation, flipX, flipY } = orientation;
  const oriented = !isIdentity(orientation);
  const groupAttrs = useMemo(
    () => (imageSize ? groupTransform(imageSize, { rotation, flipX, flipY }) : undefined),
    [imageSize, rotation, flipX, flipY],
  );
  const outputScale = doc.scale ?? 1;
  const shownSize = useMemo(() => (imageSize ? displaySize(imageSize, { rotation, flipX, flipY }) : null), [imageSize, rotation, flipX, flipY]);
  const shownCanvas = useMemo(
    () => (imageSize && canvas ? orientRect(canvas, imageSize, { rotation, flipX, flipY }) : null),
    [imageSize, canvas, rotation, flipX, flipY],
  );
  const cropRatio = useMemo(() => cropAspectRatio(cropAspect, shownSize), [cropAspect, shownSize]);
  const shownCrop = useMemo(
    () => (doc.crop && imageSize ? orientRect(doc.crop, imageSize, { rotation, flipX, flipY }) : null),
    [doc.crop, imageSize, rotation, flipX, flipY],
  );
  const shownToCapture = (shown: Rect): Rect => (imageSize ? cropToCapture(shown, imageSize, orientation) : shown);
  const [foundEdges, setFoundEdges] = useState<{ image: CaptureImage; edges: Edges } | null>(null);
  if ((tool === "crop" || tool === "cut") && image && foundEdges?.image !== image) setFoundEdges({ image, edges: imageEdges(image) });
  const captureEdges = foundEdges && foundEdges.image === image ? foundEdges.edges : NO_EDGES;
  const snapLines = useMemo(() => {
    if (!imageSize || !shownSize) return NO_EDGES;
    const lines = orientEdges(captureEdges, imageSize, { rotation, flipX, flipY });
    return grown ? withCaptureBorders(lines, shownSize) : lines;
  }, [captureEdges, imageSize, shownSize, grown, rotation, flipX, flipY]);
  const backdrop = doc.backdrop ?? null;
  const backdropImageEl = useBackdropImage(backdrop?.fill === BACKDROP_FILLS.image ? (backdrop.image ?? null) : null);
  const balance = backdrop?.balance === true;
  const borders = useMemo(() => {
    if (!balance || !image || !imageSize || !canvas) return null;
    const area = doc.crop ?? canvas;
    if (isGrown(area, imageSize)) return null;
    return measureBorders(image, area, imageSize, { rotation, flipX, flipY });
  }, [balance, image, imageSize, canvas, doc.crop, rotation, flipX, flipY]);
  const frame = useMemo(() => {
    if (!imageSize || !canvas) return null;
    const o = { rotation, flipX, flipY };
    const whole = orientRect(canvas, imageSize, o);
    if (tool === "crop" || tool === "cut") return { area: whole, bounds: whole, layout: null, picture: whole };
    const area = doc.crop ? orientRect(doc.crop, imageSize, o) : whole;
    if (!backdrop) return { area, bounds: area, layout: null, picture: area };
    const shown = picture ? orientRect(picture, imageSize, o) : null;
    const layout = backdropLayout(area, backdrop, captureScale, borders, shown);
    return { area, bounds: { x: area.x - layout.x, y: area.y - layout.y, width: layout.width, height: layout.height }, layout, picture: shown };
  }, [imageSize, canvas, picture, backdrop, tool, doc.crop, captureScale, rotation, flipX, flipY, borders]);
  const layoutRadius = frame?.layout?.radius ?? 0;
  const areaRadius = fitCanvas ? 0 : layoutRadius;
  const clipToArea = useMemo(() => {
    if (!frame) return undefined;
    const { area } = frame;
    return (ctx: Konva.Context) => roundedRectPath(ctx, area, areaRadius);
  }, [frame, areaRadius]);
  const round = useMemo(() => (fitCanvas && picture && layoutRadius > 0 ? roundedClip(picture, layoutRadius) : undefined), [fitCanvas, picture, layoutRadius]);
  const paint = useMemo(() => (frame?.layout && backdrop ? backdropPaint(backdrop, frame.layout) : []), [frame, backdrop]);
  const shownCapture = useMemo(() => {
    if (!image || !imageSize || backdrop?.fill !== BACKDROP_FILLS.blur) return image;
    const o = { rotation, flipX, flipY };
    if (isIdentity(o)) return image;
    try {
      return orientedCanvas(image, { x: 0, y: 0, ...imageSize }, imageSize, o) ?? image;
    } catch {
      return image;
    }
  }, [image, imageSize, backdrop?.fill, rotation, flipX, flipY]);
  const blurredFill = useMemo(() => {
    if (!shownCapture || !shownSize || !frame?.layout || backdrop?.fill !== BACKDROP_FILLS.blur) return null;
    try {
      return blurredBackdrop(shownCapture, blurArea(frame.area, shownSize), frame.layout);
    } catch {
      return null;
    }
  }, [shownCapture, shownSize, frame, backdrop?.fill]);
  const shadowCaster = useMemo(() => {
    if (!seeThrough || !image || !imageSize || !picture || !frame?.layout?.shadow) return null;
    try {
      return orientedCanvas(image, picture, imageSize, { rotation, flipX, flipY });
    } catch {
      return null;
    }
  }, [seeThrough, image, imageSize, picture, frame, rotation, flipX, flipY]);
  const clearParts = Boolean(frame?.layout?.shadow && imageSize && frame.picture && reachesPast(frame.picture, imageSize, { rotation, flipX, flipY }));
  const [shadowShape, setShadowShape] = useState<HTMLCanvasElement | null>(null);
  const outputBase = useMemo(() => {
    if (!imageSize || !canvas) return null;
    const area = orientRect(doc.crop ?? canvas, imageSize, { rotation, flipX, flipY });
    const layout = backdrop ? backdropLayout(area, backdrop, captureScale, borders) : area;
    return { width: layout.width, height: layout.height };
  }, [imageSize, canvas, doc.crop, backdrop, captureScale, rotation, flipX, flipY, borders]);
  const currentView = useMemo(
    () => view ?? (frame ? fitView(frame.bounds, size, captureScale) : { scale: 1 / captureScale, x: 0, y: 0 }),
    [view, frame, size, captureScale],
  );
  const liveView = useRef(currentView);
  useEffect(() => {
    liveView.current = currentView;
  }, [currentView]);
  const showView = useCallback((next: View) => {
    liveView.current = next;
    setView(next);
  }, []);
  const marqueeArea = marquee ? normalizeRect({ ...marquee.start, width: marquee.end.x - marquee.start.x, height: marquee.end.y - marquee.start.y }) : null;
  const marqueeIds = marqueeArea && (marqueeArea.width > 0 || marqueeArea.height > 0) ? shapesIn(doc.shapes, marqueeArea, rotation) : [];
  const snapThreshold = CROP_SNAP_PX / currentView.scale;
  const cropDragBox = (drag: { start: Point; end: Point; square: boolean; snap: boolean }, shown: Rect) => {
    const ratio = cropDragRatio(cropRatio, drag.square);
    return drag.snap ? snapCropDrag(drag.start, drag.end, shown, ratio, snapLines, snapThreshold) : cropBox(drag.start, drag.end, shown, ratio);
  };
  const cutStripBox = (drag: { start: number; end: number; snap: boolean }, shown: { width: number; height: number }) => {
    const lines = cutDirection === "horizontal" ? snapLines.y : snapLines.x;
    const snap = (value: number) => (drag.snap ? (nearestLine(value, lines, snapThreshold) ?? value) : value);
    return stripBox(snap(drag.start), snap(drag.end), cutDirection, shown);
  };
  const selected = useMemo(() => doc.shapes.find((shape) => shape.id === selectedId) ?? null, [doc.shapes, selectedId]);
  const pickedShapes = useMemo(() => {
    const chosen = new Set(pickedIds);
    return doc.shapes.filter((shape) => chosen.has(shape.id));
  }, [doc.shapes, pickedIds]);
  const lead = pickedShapes.length > 0 && sharedType(pickedShapes) ? pickedShapes[0] : null;
  const settling = draggedBy !== null;
  const pickedSet = useMemo(() => new Set(pickedIds), [pickedIds]);
  const captured = info?.pointer ?? null;
  const capturePointer = useMemo(() => pointerState(doc, captured, pointerByDefault), [doc, captured, pointerByDefault]);
  const pointerSource = captured && capturePointer ? pointerImageSource(captured, capturePointer, captureScale) : null;
  const pointerImage = usePointerImage(pointerSource);
  const sprite = captured && capturePointer ? pointerSprite(captured, capturePointer, captureScale) : null;
  const pointerSelected = selectedId === POINTER_ID && Boolean(capturePointer?.shown);
  const steps = useMemo(() => stepNumbers(doc.shapes), [doc.shapes]);
  const panning = tool === "pan" || spaceHeld;
  const editable = !panning && tool !== "crop" && tool !== "cut" && !eyedropper;

  const lineSelected = hasLineHandles(selected);
  const editingId = textDraft?.id ?? null;

  useEffect(() => {
    const transformer = transformerRef.current;
    if (!transformer) return;
    const node = selectedId && editable && !lineSelected && editingId !== selectedId ? contentRef.current?.findOne(`#${selectedId}`) : null;
    transformer.nodes(node ? [node] : []);
    transformer.getLayer()?.batchDraw();
  }, [selectedId, editable, lineSelected, doc, pointerImage, editingId]);

  const cropHandles = tool === "crop" && !panning && Boolean(doc.crop) && !cropDrag;
  useEffect(() => {
    if (!cropHandles && container.current) container.current.style.cursor = "";
    const transformer = cropTransformerRef.current;
    if (!transformer) return;
    const node = cropHandles ? cropBoxRef.current : null;
    transformer.nodes(node ? [node] : []);
    transformer.getLayer()?.batchDraw();
  }, [cropHandles, doc.crop, cropRatio]);

  useEffect(() => {
    if (!notice) return;
    const timer = window.setTimeout(() => setNotice(null), notice.ms ?? MESSAGE_MS);
    return () => window.clearTimeout(timer);
  }, [notice]);

  useEffect(() => {
    if (!panel) return;
    const onPointerDown = (event: PointerEvent) => {
      if (!(event.target instanceof Node)) return;
      const anchor = panel === "backdrop" ? backdropRef.current : moreRef.current;
      if (anchor?.contains(event.target) || (panel === "ai" && container.current?.contains(event.target))) return;
      if (panel === "resize" && anchor?.contains(document.activeElement)) settleFocus();
      setPanel(null);
    };
    document.addEventListener("pointerdown", onPointerDown);
    return () => document.removeEventListener("pointerdown", onPointerDown);
  }, [panel]);

  useEffect(() => {
    let live = true;
    const load = () => {
      getSettings()
        .then((settings) => {
          if (live) setAiOff(!settings.ai?.enabled);
        })
        .catch(ignore);
    };
    load();
    const listening = onSettingsChanged(load).catch(() => null);
    return () => {
      live = false;
      listening.then((stop) => stop?.()).catch(ignore);
    };
  }, []);

  const shownPointer = (): Point | null => stageRef.current?.getRelativePointerPosition() ?? null;
  const pointer = (): Point | null => {
    const at = shownPointer();
    return at && imageSize ? toCapture(at, imageSize, orientation) : at;
  };

  const textAt = useRef<Point | null>(null);
  const keycapAt = useRef<{ shown: Point; at: Point } | null>(null);
  const committedDraft = useRef<TextDraft | null>(null);
  const commitText = useCallback(() => {
    if (!textDraft || committedDraft.current === textDraft) return;
    committedDraft.current = textDraft;
    const value = textDraft.value.trim();
    const label = value.slice(0, MAX_KEYCAP_LABEL);
    const existing = textDraft.id ? doc.shapes.find((shape) => shape.id === textDraft.id) : undefined;
    if (existing?.type === "stamp") {
      if (!label) commit(deleteShape(doc, existing.id));
      else if (label !== existing.label) commit(replaceShape(doc, { ...existing, label }));
      setTextDraft(null);
      return;
    }
    if (textDraft.keycap) {
      if (label) {
        const keycap = placeStamp({ name: KEYCAP.name, label }, textDraft.keycap, { color: style.color, stampSize: drawnSize("stamp") });
        commit(addShape(doc, keycap));
        setSelectedId(keycap.id);
      }
      setTextDraft(null);
      return;
    }
    const lines = lineHeightFields(value);
    const corner = (fontSize: number) =>
      imageSize ? textCorner(textDraft.at, { text: value, fontSize, ...lines }, imageSize, orientation) : textDraft.at;
    if (existing && (existing.type === "text" || existing.type === "callout")) {
      if (value === existing.text) {
        setTextDraft(null);
        return;
      }
      const edited = { ...existing, text: value, ...corner(existing.fontSize) };
      if (isIdentity(orientation)) Object.assign(edited, { x: existing.x, y: existing.y });
      delete edited.lineHeight;
      Object.assign(edited, lines);
      commit(value ? replaceShape(doc, edited) : deleteShape(doc, existing.id));
    } else if (value && textDraft.tail) {
      const fontSize = drawnSize("callout");
      const at = corner(fontSize);
      const callout: CalloutShape = {
        id: newId(),
        type: "callout",
        color: style.color,
        x: at.x,
        y: at.y,
        text: value,
        fontSize,
        ...lines,
        ...(style.background ? { background: true } : {}),
        tail: textDraft.tail,
      };
      commit(addShape(doc, callout));
      setSelectedId(callout.id);
    } else if (value) {
      const at = corner(drawnSize("text"));
      const text: TextShape = {
        id: newId(),
        type: "text",
        color: style.color,
        x: at.x,
        y: at.y,
        text: value,
        fontSize: drawnSize("text"),
        ...lines,
        ...textLookFields(textLook(style)),
      };
      commit(addShape(doc, text));
      setSelectedId(text.id);
    }
    setTextDraft(null);
  }, [textDraft, doc, commit, style, drawnSize, imageSize, orientation, setSelectedId]);

  const suppressDrag = (node: Konva.Node) => {
    suppressedDrag.current = { node, draggable: node.draggable() };
    node.draggable(false);
  };

  const onMouseDown = (event: Konva.KonvaEventObject<MouseEvent>) => {
    if (swallowDown.current) {
      swallowDown.current = false;
      return;
    }
    if (event.evt.button !== 0) return;
    if (eyedropper && !spaceHeld) {
      pickColorAt();
      return;
    }
    const override = modifierTool(event.evt, tool);
    if (spaceHeld || (panning && !override)) return;
    const at = pointer();
    if (!at) return;
    if (hold.current) hold.current.used = true;
    const hit = hitTarget(event.target);
    if (hit.handle) return;
    const drawWith = override ?? tool;
    const pressed = hit.annotation && !override && DRAGGED_OUT.has(tool) ? doc.shapes.find((shape) => shape.id === hit.annotation?.id()) : undefined;
    const onEdge = pressed !== undefined && isOutline(pressed) && !pickedIds.includes(pressed.id);
    edgePress.current = onEdge
      ? { id: pressed.id, at: stageRef.current?.getPointerPosition() ?? null, before: event.evt.shiftKey ? pickedIds : null }
      : null;
    if (override || onEdge) {
      if (hit.annotation) suppressDrag(hit.annotation);
      else if (hit.crop) suppressDrag(hit.crop);
      else if (panning) suppressDrag(event.target.getStage() ?? event.target);
    } else if (hit.annotation || hit.crop) {
      return;
    }
    if (drawWith === "select") {
      const add = event.evt.shiftKey;
      if (!add) setSelectedId(null);
      setMarquee({ start: at, end: at, add });
      return;
    }
    if (textDraft) return;
    setSelectedId(null);
    if (drawWith === "text") {
      textAt.current = shownPointer() ?? at;
      return;
    }
    if (drawWith === "callout") {
      const shown = shownPointer() ?? at;
      setCalloutDrag({ tip: at, start: shown, end: shown });
      return;
    }
    if (drawWith === "stamp" && needsLabel(pickedStamp(style))) {
      keycapAt.current = { shown: shownPointer() ?? at, at };
      return;
    }
    if (drawWith === "crop") {
      const shown = shownPointer() ?? at;
      setCropDrag({ start: shown, end: shown, square: event.evt.shiftKey, snap: !event.evt.altKey });
      return;
    }
    if (drawWith === "cut") {
      const shown = shownPointer() ?? at;
      const along = cutDirection === "horizontal" ? shown.y : shown.x;
      setCutDrag({ start: along, end: along, snap: !event.evt.altKey });
      return;
    }
    const shape = beginShape(drawWith, at, drawStyle(drawWith));
    if (shape?.type === "step" || shape?.type === "stamp") {
      commit(addShape(doc, shape));
      setSelectedId(shape.id);
    } else {
      setDraft(shape);
    }
  };

  const followDrag = (event: MouseEvent) => {
    if (!draft && !cropDrag && !calloutDrag && !cutDrag && !marquee) return;
    const at = pointer();
    if (!at) return;
    if (marquee) setMarquee({ ...marquee, end: at });
    if (calloutDrag) setCalloutDrag({ ...calloutDrag, end: shownPointer() ?? at });
    if (draft) setDraft(dragShape(draft, at, event.shiftKey));
    if (cropDrag) setCropDrag({ ...cropDrag, end: shownPointer() ?? at, square: event.shiftKey, snap: !event.altKey });
    if (cutDrag) {
      const shown = shownPointer() ?? at;
      setCutDrag({ ...cutDrag, end: cutDirection === "horizontal" ? shown.y : shown.x, snap: !event.altKey });
    }
  };

  const onMouseMove = (event: Konva.KonvaEventObject<MouseEvent>) => {
    if (eyedropper) followDropper();
    followDrag(event.evt);
  };

  const addDrawn = (drawn: Shape): boolean => {
    const finished = finishShape(drawn);
    if (!finished) return false;
    let shape = finished;
    if (finished.type === "highlighter") {
      const band = image ? imageTextBand(image, finished.points, bandReach(finished.strokeWidth)) : null;
      shape = band
        ? fitToBand(finished, band, drawnSize("highlighter"))
        : { ...finished, points: straightenPath(finished.points, finished.strokeWidth) };
    }
    if (finished.type === "blur" && image) {
      shape = { ...finished, pixelSize: coverStrength(imageTextHeight(image, finished), finished.pixelSize, blurMode(finished)) };
    }
    commit(addShape(doc, shape));
    setSelectedId(shape.id);
    return true;
  };

  const onMouseUp = () => {
    if (suppressedDrag.current) {
      suppressedDrag.current.node.draggable(suppressedDrag.current.draggable);
      suppressedDrag.current = null;
    }
    const press = edgePress.current;
    edgePress.current = null;
    if (press?.at) {
      const now = stageRef.current?.getPointerPosition() ?? press.at;
      if (Math.hypot(now.x - press.at.x, now.y - press.at.y) < CALLOUT_CLICK_PX) {
        setDraft(null);
        setCalloutDrag(null);
        setPicked(press.before ? toggled(press.before, press.id) : [press.id]);
        return;
      }
    }
    if (soloOnRelease.current) {
      setSelectedId(soloOnRelease.current);
      soloOnRelease.current = null;
    }
    if (marquee) {
      if (marqueeIds.length > 0) setPicked((now) => (marquee.add ? [...new Set([...now, ...marqueeIds])] : marqueeIds));
      setMarquee(null);
    }
    if (textAt.current) {
      setTextDraft({ at: textAt.current, value: "" });
      textAt.current = null;
    }
    if (calloutDrag) {
      const end = shownPointer() ?? calloutDrag.end;
      const clicked = Math.hypot(end.x - calloutDrag.start.x, end.y - calloutDrag.start.y) * currentView.scale < CALLOUT_CLICK_PX;
      const offset = defaultTailOffset(drawnSize("callout"));
      const shownTip = { x: end.x + offset.x, y: end.y + offset.y };
      const tail = clicked ? (imageSize ? toCapture(shownTip, imageSize, orientation) : shownTip) : calloutDrag.tip;
      setTextDraft({ at: end, value: "", tail });
      setCalloutDrag(null);
    }
    if (keycapAt.current) {
      setTextDraft({ at: keycapAt.current.shown, value: "", keycap: keycapAt.current.at });
      keycapAt.current = null;
    }
    if (draft) {
      if (!addDrawn(draft) && draft.type === "blur") void blurWord({ x: draft.x, y: draft.y });
      setDraft(null);
    }
    if (cropDrag && shownCanvas) {
      const shown = cropDragBox(cropDrag, shownCanvas);
      if (shown.width >= MIN_SIZE && shown.height >= MIN_SIZE) commit({ ...doc, crop: shownToCapture(shown) });
      setCropDrag(null);
    }
    if (cutDrag && shownSize && imageSize) {
      const cut = cutFromStrip(cutStripBox(cutDrag, shownSize), imageSize, orientation, cutEdge);
      if (cut && takesWholeCrop(cut, doc.crop)) setMessage("Not cut: that strip holds all that the crop keeps. Change or reset the crop first.");
      else if (cut) commit(cutAnnotations(doc, cut));
      setCutDrag(null);
    }
  };

  const restoreCuts = () => {
    if (!doc.cuts?.length) return;
    commit(restoreStrips(doc));
    setSelectedId(null);
  };

  const zoomBy = useCallback(
    (factor: number) => showView(zoomAt(liveView.current, { x: size.width / 2, y: size.height / 2 }, factor, captureScale)),
    [showView, size, captureScale],
  );
  const zoomToActual = useCallback(() => zoomBy(1 / captureScale / liveView.current.scale), [zoomBy, captureScale]);

  const pickTool = useCallback((next: Tool) => {
    setTool(next);
    setWheelAt(null);
    setEyedropper(false);
    setDropperAt(null);
    if (next !== "select") setSelectedId(null);
  }, [setSelectedId]);

  const restoreTool = useCallback((previous: Tool) => {
    setTool(previous);
    if (previous === "crop" || previous === "cut" || previous === "pan") setSelectedId(null);
  }, [setSelectedId]);

  const closeWheel = useCallback((event: PointerEvent) => {
    setWheelAt(null);
    const target = event.target;
    swallowDown.current = target instanceof Node && Boolean(container.current?.contains(target)) && !isTyping(target);
  }, []);

  const onContextMenu = (event: ReactMouseEvent<HTMLDivElement>) => {
    if (isTyping(event.target)) return;
    event.preventDefault();
    if (event.ctrlKey || !image) return;
    const box = event.currentTarget.getBoundingClientRect();
    setDraft(null);
    setCropDrag(null);
    setCalloutDrag(null);
    setCutDrag(null);
    setMarquee(null);
    setWheelAt(clampWheel({ x: event.clientX - box.left, y: event.clientY - box.top }, size));
  };

  const pickCropAspect = (aspect: CropAspect) => {
    setCropAspect(aspect);
    const ratio = cropAspectRatio(aspect, shownSize);
    if (!doc.crop || !shownCrop || !ratio) return;
    const fitted = shownToCapture(fitCropToRatio(shownCrop, ratio));
    const same = fitted.x === doc.crop.x && fitted.y === doc.crop.y && fitted.width === doc.crop.width && fitted.height === doc.crop.height;
    if (!same) commit({ ...doc, crop: fitted });
  };

  const showCropEdit = (next: Rect | null) => {
    cropEditRef.current = next;
    setCropEdit(next);
  };

  const placeCropBox = (node: Konva.Node, next: Rect) => {
    node.setAttrs({ ...next, scaleX: 1, scaleY: 1 });
    showCropEdit(next);
  };

  const onCropDragMove = (event: Konva.KonvaEventObject<DragEvent>) => {
    const from = cropEditRef.current ?? shownCrop;
    if (!from || !shownCanvas) return;
    const moved = moveCrop(from, event.target.position(), shownCanvas);
    placeCropBox(event.target, event.evt?.altKey ? moved : snapCropEdges(moved, ALL_SIDES, snapLines, snapThreshold, shownCanvas));
  };

  const onCropTransform = (event: Konva.KonvaEventObject<Event>) => {
    const from = cropEditRef.current ?? shownCrop;
    if (!from || !shownCanvas) return;
    const node = event.target;
    const anchor = cropTransformerRef.current?.getActiveAnchor();
    const sides = anchor ? anchorSides(anchor) : null;
    const box = scaledBox(node);
    const resized = resizeCrop(from, sides ? holdCropSides(from, box, sides) : box, shownCanvas, cropRatio);
    const unsnapped = (event.evt as MouseEvent | undefined)?.altKey;
    placeCropBox(node, !sides || unsnapped ? resized : snapCropEdges(resized, sides, snapLines, snapThreshold, shownCanvas, cropRatio));
  };

  const commitCropEdit = () => {
    const edited = cropEditRef.current;
    showCropEdit(null);
    const now = doc.crop;
    if (!edited || !now) return;
    const next = shownToCapture(edited);
    if (next.x !== now.x || next.y !== now.y || next.width !== now.width || next.height !== now.height) commit({ ...doc, crop: next });
  };

  const cropCursor = (cursor: string) => {
    if (container.current) container.current.style.cursor = cursor;
  };

  const pickShape = useStable((id: string, add: boolean) => {
    if (add) setPicked(toggled(pickedIds.filter((kept) => kept !== POINTER_ID), id));
    else if (pickedIds.length > 1 && pickedIds.includes(id)) soloOnRelease.current = id;
    else setSelectedId(id);
  });

  const draggedDelta = (id: string, transform: NodeTransform): Point | null => {
    const shape = pickedIds.length > 1 && pickedIds.includes(id) ? doc.shapes.find((candidate) => candidate.id === id) : undefined;
    if (!shape) return null;
    const from = nodeOrigin(shape);
    return { x: transform.x - from.x, y: transform.y - from.y };
  };

  const pickedStrength = drawStyle("blur").blurStrength ?? DEFAULT_PIXEL_SIZE;
  const covered = useCallback(
    (next: Annotations) => coverMoved(doc, next, pickedStrength),
    [doc, coverMoved, pickedStrength],
  );

  const changeShape = useStable((id: string, transform: NodeTransform) => {
    setMoving(null);
    endSetMove();
    const by = draggedDelta(id, transform);
    const shape = doc.shapes.find((candidate) => candidate.id === id);
    if (!shape) return;
    const next = by ? dragShapes(doc, pickedIds, by) : replaceShape(doc, transformShape(shape, transform));
    commit(covered(next));
  });

  const spotlit = doc.shapes.some((shape) => shape.type === "spotlight");
  const redrawn = useMemo(
    () => new Set(pickedShapes.filter((shape) => REDRAWN.has(shape.type) || (spotlit && shape.type === "blur")).map((shape) => shape.id)),
    [pickedShapes, spotlit],
  );
  const moveSetBy = useStable((lead: string | null, by: Point) => {
    const started = setMove.current === null;
    const move = (setMove.current ??= beginSetMove(contentRef.current, pickedIds, lead, redrawn));
    shiftSet(move, by);
    outlinesRef.current?.position(by);
    if (started || redrawn.size > 0) setDraggedBy({ lead, by });
  });

  const moveShapeLive = useStable((id: string, transform: NodeTransform) => {
    soloOnRelease.current = null;
    const by = draggedDelta(id, transform);
    if (by) moveSetBy(id, by);
    else if (id === selectedId && (lineSelected || (selected && FOLLOWED.has(selected.type)))) setMoving({ id, transform });
  });

  const moveInside = useStable((id: string, transform: NodeTransform) => {
    moveShapeLive(id, transform);
    if (id === selectedId) setMoving({ id, transform });
  });

  const editText = useStable((id: string) => {
    const text = doc.shapes.find((candidate) => candidate.id === id);
    if (!text || !imageSize) return;
    if (text.type === "text" || text.type === "callout") {
      setTextDraft({ id, at: shownTextCorner(text, imageSize, orientation), value: text.text, ...(text.type === "callout" ? { tail: text.tail } : {}) });
    } else if (text.type === "stamp" && text.name === KEYCAP.name) {
      const centre = toDisplay({ x: text.x, y: text.y }, imageSize, orientation);
      const box = stampBox(text);
      setTextDraft({ id, at: { x: centre.x - box.width / 2, y: centre.y - box.height / 2 }, value: text.label ?? "" });
    }
  });

  const commitLine = (shape: LineShape) => {
    setBending(null);
    const old = doc.shapes.find((candidate) => candidate.id === shape.id);
    if (old && JSON.stringify(old) !== JSON.stringify(shape)) commit(replaceShape(doc, shape));
  };

  const restyleSelected = useCallback(
    (next: Partial<Style>, put = commit) => {
      const restyled = restyleShapes(doc, pickedIds, next);
      if (restyled === doc) return;
      const placed = next.fontSize && imageSize ? { ...restyled, shapes: keepTextCorners(doc.shapes, restyled.shapes, imageSize, orientation) } : restyled;
      put(next.blurMode ? covered(placed) : placed);
    },
    [pickedIds, doc, commit, covered, imageSize, orientation],
  );

  const optionsFor = lead?.type ?? tool;
  const editingHighlight = lead?.type === "highlighter" && tool !== "highlighter";
  const barColor =
    lead?.type === "highlighter"
      ? lead.color
      : optionsFor === "highlighter"
        ? (highlighterColor ?? HIGHLIGHTER_COLOR)
        : style.color;
  const shownColor = ((lead && "color" in lead ? lead.color : undefined) ?? barColor).toLowerCase();

  const changeStyle = useCallback(
    (next: Partial<Pick<Style, "color" | "fill" | "background" | "textStyle" | "blurMode" | "zoom" | "lens" | "lensLine">>, put = commit) => {
      if (editingHighlight) {
        restyleSelected(next, put);
        return;
      }
      if (next.color !== undefined && optionsFor === "highlighter") {
        setHighlighterColor(next.color.toLowerCase());
        const rest = { ...next };
        delete rest.color;
        if (Object.keys(rest).length > 0) setStyle((now) => ({ ...now, ...rest }));
        restyleSelected(next, put);
        return;
      }
      setStyle((now) => ({ ...now, ...next }));
      restyleSelected(next, put);
    },
    [editingHighlight, optionsFor, restyleSelected, commit],
  );

  const stopEyedropper = useCallback(() => {
    setEyedropper(false);
    setDropperAt(null);
  }, []);

  const toggleEyedropper = useCallback(() => {
    if (eyedropper) {
      stopEyedropper();
      return;
    }
    setEyedropper(true);
    setWheelAt(null);
  }, [eyedropper, stopEyedropper]);

  const followDropper = () => {
    const onCanvas = stageRef.current?.getPointerPosition();
    const at = pointer();
    const pixel = at && imageSize ? capturePixel(at, imageSize) : null;
    setDropperAt(onCanvas && pixel ? { pointer: onCanvas, pixel } : null);
  };

  const pickColorAt = () => {
    const at = pointer();
    const pixel = at && imageSize ? capturePixel(at, imageSize) : null;
    if (!pixel || !image) return;
    const color = pixelColor(image, pixel);
    stopEyedropper();
    if (color) changeStyle({ color });
    else setMessage("Could not read the colour there.");
  };

  const showFavorites = (next: string[]) => {
    favoritesRef.current = next;
    setFavorites(next);
  };

  const changeFavorites = (update: (colors: string[]) => string[]) => {
    if (!favoritesRef.current) return;
    showFavorites(update(favoritesRef.current));
    favoritesQueue.current = favoritesQueue.current
      .then(async () => {
        const stored = parseFavoriteColors((await getEditorPreferences()).favoriteColors);
        showFavorites(parseFavoriteColors(await setFavoriteColors(update(stored))));
      })
      .catch((err: unknown) => setMessage(`Could not save favourites: ${errorText(err)}`));
  };

  const saveFavorite = () => {
    const color = shownColor;
    changeFavorites((colors) => (canSaveFavorite(colors, color) ? [...colors, color] : colors));
  };

  const removeFavorite = (color: string) => changeFavorites((colors) => colors.filter((candidate) => candidate !== color));

  const pickStampId = (id: string) => {
    setStyle((now) => ({ ...now, stamp: id }));
    if (lead?.type === "stamp") restyleSelected(lead.color ? { stamp: id } : { stamp: id, color: style.color });
  };

  const shownStamp = lead?.type === "stamp" ? pickId({ name: lead.name, label: lead.label }) : (style.stamp ?? DEFAULT_STAMP);
  const colourless = COLOURLESS.has(optionsFor) || (optionsFor === "stamp" && !takesColor(pickedStamp({ stamp: shownStamp }).name));
  const shownBlur = lead?.type === "blur" ? blurMode(lead) : (style.blurMode ?? "pixelate");
  const width = optionsFor === "blur" && shownBlur === "solid" ? null : widthKind(optionsFor);
  const shownWidth = lead ? shapePoints(lead, widthFor(widths, optionsFor), captureScale) : Math.round(widthFor(widths, optionsFor));

  const changeWidth = useCallback(
    (next: number) => {
      if (!width) return;
      if (!editingHighlight) setWidths((now) => ({ ...now, [optionsFor]: next }));
      const drawn = toPixels(next, captureScale);
      restyleSelected({ [WIDTH_FIELDS[width.preview]]: width.preview === "strength" ? Math.round(drawn) : drawn, captureScale });
    },
    [width, editingHighlight, optionsFor, restyleSelected, captureScale],
  );

  const stepWidth = useCallback(
    (direction: -1 | 1) => {
      if (width) changeWidth(stepStrokeWidth(shownWidth, direction, width.presets));
    },
    [width, shownWidth, changeWidth],
  );

  const onWheel = (event: Konva.KonvaEventObject<WheelEvent>) => {
    event.evt.preventDefault();
    if (event.evt.altKey) {
      widthScroll.current += event.evt.deltaY;
      if (Math.abs(widthScroll.current) < WIDTH_SCROLL_STEP) return;
      stepWidth(widthScroll.current < 0 ? 1 : -1);
      widthScroll.current = 0;
      return;
    }
    const screen = stageRef.current?.getPointerPosition();
    if (!screen || !frame) return;
    gesture.current = wheelGesture(gesture.current, event.evt, IS_MAC, performance.now());
    const factor = wheelZoom(gesture.current.kind, event.evt);
    if (factor !== null) showView(zoomAt(liveView.current, screen, factor, captureScale));
    else showView(panBy(liveView.current, event.evt.deltaX, event.evt.deltaY, frame.bounds, size));
  };

  const pinchAt = useStable((factor: number, clientX: number, clientY: number) => {
    const box = container.current?.getBoundingClientRect();
    if (box) showView(zoomAt(liveView.current, { x: clientX - box.left, y: clientY - box.top }, factor, captureScale));
  });
  useEffect(() => {
    const canvasEl = container.current;
    if (!canvasEl) return;
    let before = 1;
    const onStart = (event: Event) => {
      event.preventDefault();
      before = 1;
    };
    const onChange = (event: Event) => {
      event.preventDefault();
      const { scale, clientX, clientY } = event as Event & { scale: number; clientX: number; clientY: number };
      if (!(scale > 0)) return;
      pinchAt(scale / before, clientX, clientY);
      before = scale;
    };
    canvasEl.addEventListener("gesturestart", onStart);
    canvasEl.addEventListener("gesturechange", onChange);
    return () => {
      canvasEl.removeEventListener("gesturestart", onStart);
      canvasEl.removeEventListener("gesturechange", onChange);
    };
  }, [pinchAt]);

  const removeSelected = useCallback(() => {
    if (pickedIds.length === 0) return;
    if (selectedId === POINTER_ID) {
      if (capturePointer) commit(showPointer(doc, capturePointer, false));
    } else {
      commit(deleteShapes(doc, pickedIds));
    }
    setSelectedId(null);
  }, [pickedIds, selectedId, doc, commit, capturePointer, setSelectedId]);

  const togglePointer = () => {
    if (!capturePointer) return;
    commit(showPointer(doc, capturePointer, !capturePointer.shown));
    if (capturePointer.shown && selectedId === POINTER_ID) setSelectedId(null);
  };

  const pickPointerLook = (look: PointerLook | null) => {
    if (capturePointer) commit(changePointerLook(doc, capturePointer, look));
  };

  const commitPointerNode = (node: Konva.Node) => {
    const transform = { x: node.x(), y: node.y(), scaleX: node.scaleX(), scaleY: node.scaleY() };
    node.scale({ x: 1, y: 1 });
    if (!sprite || !capturePointer || !canvas) return;
    const placedPointer = pointerInside(sprite, transformPointer(sprite, capturePointer, transform), capturePointer, canvas);
    const { x, y } = pointerBox(sprite, placedPointer);
    node.position({ x, y });
    commit(withPointer(doc, capturePointer, placedPointer));
  };

  const holdPointerNode = (node: Konva.Node) => {
    if (!sprite || !capturePointer || !canvas) return;
    const { hotX, hotY } = sprite;
    const { scale } = capturePointer;
    const held = pointerInside(sprite, { ...capturePointer, x: node.x() + hotX * scale, y: node.y() + hotY * scale }, capturePointer, canvas);
    const { x, y } = pointerBox(sprite, held);
    node.position({ x, y });
  };

  const duplicateSelected = useCallback(() => {
    const copies = duplicateShapes(doc, pickedIds, toCaptureDelta({ x: DUPLICATE_OFFSET * captureScale, y: DUPLICATE_OFFSET * captureScale }, orientation));
    if (copies.ids.length === 0) return;
    commit(copies.doc);
    setPicked(copies.ids);
  }, [pickedIds, doc, commit, orientation, captureScale]);

  const forward = useMemo(() => reorderShapes(doc, pickedIds, 1), [doc, pickedIds]);
  const backward = useMemo(() => reorderShapes(doc, pickedIds, -1), [doc, pickedIds]);
  const reorderSelected = useCallback(
    (direction: 1 | -1, all = false) => {
      const next = all ? moveToEnd(doc, pickedIds, direction) : direction === 1 ? forward : backward;
      if (next !== doc) commit(next);
    },
    [forward, backward, doc, pickedIds, commit],
  );

  const selectAll = useCallback(() => {
    if (!editable) pickTool("select");
    setPicked(doc.shapes.map((shape) => shape.id));
  }, [editable, pickTool, doc.shapes]);

  const placing = useRef({ view: currentView, imageSize, orientation });
  useEffect(() => {
    placing.current = { view: currentView, imageSize, orientation };
  }, [currentView, imageSize, orientation]);
  const addImage = useCallback(
    async (src: string, place: (size: { width: number; height: number }, on: Placing) => Shape) => {
      const element = await loadAssetImage(src);
      seedAssetImage(src, element);
      const { imageSize: capture, orientation } = placing.current;
      if (!capture) return;
      const shape = place({ width: element.naturalWidth || element.width, height: element.naturalHeight || element.height }, { capture, orientation });
      commit(addShape(docRef.current, shape));
      setSelectedId(shape.id);
    },
    [commit, seedAssetImage, setSelectedId],
  );

  const pasteImage = useCallback(async () => {
    try {
      const src = await addClipboardImage();
      await addImage(src, (size, on) => imageBeside(src, size, canvasRef.current ?? { x: 0, y: 0, ...on.capture }, on));
    } catch (err) {
      setMessage(`Could not paste: ${errorText(err)}`);
    }
  }, [addImage, setMessage]);

  const previewNudge = useCallback(
    (next: Annotations) => {
      if (next === doc) return;
      if (nudgeRun.current === null) {
        settle();
        nudgedFrom.current = doc;
      } else window.clearTimeout(nudgeRun.current);
      nudgeRun.current = window.setTimeout(endNudges, NUDGE_RUN_MS);
      previewDoc(next);
    },
    [doc, settle, endNudges, previewDoc],
  );

  const nudgeSelected = useCallback(
    (by: Point) => {
      const move = toCaptureDelta(by, orientation);
      if (pickedIds.length > 1) {
        if (setMove.current?.lead) return;
        const from = setMove.current?.by ?? { x: 0, y: 0 };
        moveSetBy(null, { x: from.x + move.x, y: from.y + move.y });
        window.clearTimeout(nudgeRun.current ?? undefined);
        nudgeRun.current = window.setTimeout(endNudges, NUDGE_RUN_MS);
        return;
      }
      const next =
        selectedId === POINTER_ID
          ? capturePointer && canvas && sprite && withPointer(doc, capturePointer, pointerInside(sprite, movePointer(capturePointer, move.x, move.y), capturePointer, canvas))
          : nudgeShapes(doc, pickedIds, move);
      if (next) previewNudge(next);
    },
    [pickedIds, selectedId, capturePointer, sprite, canvas, doc, endNudges, moveSetBy, previewNudge, orientation],
  );

  const pickNeighbour = (direction: 1 | -1) => {
    const ids = [...doc.shapes.map((shape) => shape.id), ...(capturePointer?.shown ? [POINTER_ID] : [])];
    const next = neighbourId(ids, selectedId, direction);
    if (next === null) return;
    setSelectedId(next);
    const shape = doc.shapes.find((candidate) => candidate.id === next);
    setMessage(`${shape ? toolLabel(shape.type) : "Pointer"}, ${ids.indexOf(next) + 1} of ${ids.length}`);
  };

  const drawWithKeys = () => {
    if (!image || !imageSize || !frame || textDraft) return;
    const seen = seenPart(frame.area, currentView, size);
    const middle = { x: Math.round(seen.x + seen.width / 2), y: Math.round(seen.y + seen.height / 2) };
    const at = toCapture(middle, imageSize, orientation);
    if (tool === "crop") {
      if (!doc.crop) {
        const box = middleOf(seen, KEY_CROP_SHARE);
        commit({ ...doc, crop: shownToCapture(cropRatio ? fitCropToRatio(box, cropRatio) : box) });
      }
      setMessage(KEY_HINT);
    } else if (MOUSE_ONLY.has(tool)) {
      setMessage(`${toolLabel(tool)} needs a mouse`);
    } else if (tool === "text") {
      setTextDraft({ at: middle, value: "" });
    } else if (tool === "callout") {
      const offset = defaultTailOffset(drawnSize("callout"));
      setTextDraft({ at: middle, value: "", tail: toCapture({ x: middle.x + offset.x, y: middle.y + offset.y }, imageSize, orientation) });
    } else if (tool === "stamp" && needsLabel(pickedStamp(style))) {
      setTextDraft({ at: middle, value: "", keycap: at });
    } else if (tool === "step" || tool === "stamp") {
      const shape = beginShape(tool, at, drawStyle(tool));
      if (shape) addDrawn(shape);
    } else {
      const shape = shapeIn(tool, middleOf(seen, KEY_DRAWN_SHARE), drawStyle(tool), imageSize, orientation);
      if (shape && addDrawn(shape)) setMessage(KEY_HINT);
    }
  };

  const takeCanvasKey = useStable((event: KeyboardEvent): boolean => {
    if (canvasKeys.current === "off" || event.target !== container.current || event.defaultPrevented || eyedropper) return false;
    if (event.key === "Enter" && !event.altKey && tool !== "pan") {
      event.preventDefault();
      if (event.repeat) return true;
      if (hold.current) hold.current.used = true;
      setCanvasKeys("on");
      if (tool === "select") pickNeighbour(event.shiftKey ? -1 : 1);
      else drawWithKeys();
      return true;
    }
    const by = canvasKeys.current === "on" ? nudgeDelta(event.key, event.shiftKey) : null;
    if (!by || !imageSize) return false;
    if (tool === "crop" && shownCrop && shownCanvas) {
      event.preventDefault();
      const next = event.altKey
        ? stepCropSize(shownCrop, by, shownCanvas, cropRatio)
        : moveCrop(shownCrop, { x: shownCrop.x + by.x, y: shownCrop.y + by.y }, shownCanvas);
      const moved = next.x !== shownCrop.x || next.y !== shownCrop.y || next.width !== shownCrop.width || next.height !== shownCrop.height;
      if (moved) previewNudge({ ...doc, crop: shownToCapture(next) });
      return true;
    }
    if (!event.altKey || pickedIds.length === 0) return false;
    event.preventDefault();
    if (selected) previewNudge(replaceShape(doc, resizeShape(selected, by, imageSize, orientation)));
    return true;
  });

  const reorient = useCallback(
    (next: Orientation) => {
      commit(withOrientation(doc, next));
      if (next.rotation !== orientation.rotation) setView(null);
    },
    [doc, commit, orientation.rotation],
  );
  const rotateBy = useCallback((direction: -1 | 1) => reorient(rotate(orientation, direction)), [reorient, orientation]);

  const commitScale = (next: number) => {
    const resized = withScale(doc, next);
    if ((resized.scale ?? 1) !== outputScale) commit(resized);
  };

  const commitBackdrop = (next: Backdrop | null) => {
    if (next) setLastBackdrop(next);
    if (sameBackdrop(doc.backdrop, next)) settle();
    else commit({ ...doc, backdrop: next });
  };

  const previewBackdrop = (next: Backdrop) => {
    setLastBackdrop(next);
    preview({ ...doc, backdrop: next });
  };

  const showPresets = (next: SavedBackdrop[]) => {
    presetsRef.current = next;
    setPresets(next);
  };

  const queuePresets = (step: () => Promise<void>) => {
    presetsQueue.current = presetsQueue.current
      .then(step)
      .catch((err: unknown) => setMessage(`Could not save presets: ${errorText(err)}`));
  };

  const storedPresets = async () => parseBackdropPresets((await getEditorPreferences()).backdropPresets);

  const refreshPresets = () => {
    if (!presetsRef.current) return;
    queuePresets(async () => showPresets(await storedPresets()));
  };

  const changePresets = (update: (presets: SavedBackdrop[]) => SavedBackdrop[]) => {
    if (!presetsRef.current) return;
    showPresets(update(presetsRef.current));
    queuePresets(async () => {
      const next = update(await storedPresets());
      showPresets(await setBackdropPresets(next).then(parseBackdropPresets));
    });
  };

  const savePreset = async () => {
    const current = doc.backdrop;
    if (!current || !presetsRef.current || presetsRef.current.length >= MAX_BACKDROP_PRESETS) return;
    let backdrop = current;
    if (current.fill === BACKDROP_FILLS.image && current.image) {
      try {
        backdrop = { ...current, image: await saveBackdropPresetImage(current.image) };
      } catch (err) {
        setMessage(`Could not save the preset: ${errorText(err)}`);
        return;
      }
    }
    const id = newId();
    changePresets((presets) =>
      presets.length >= MAX_BACKDROP_PRESETS ? presets : [...presets, { id, name: presetName(presets), backdrop }],
    );
    if (backdrop !== current) commitBackdrop(backdrop);
  };

  const render = useCallback(
    async (format: ExportFormat) => {
      flushSync(endNudges);
      await Promise.all([assetsReady(), stampsReady()]);
      const layer = contentRef.current;
      if (!layer || !imageSize || !canvas) throw new Error("The capture has not loaded yet.");
      const o = { rotation, flipX, flipY };
      const shown = shownCapture && shownCapture !== image ? shownCapture : null;
      const area = shown
        ? blurArea(orientRect(doc.crop ?? canvas, imageSize, o), displaySize(imageSize, o))
        : blurArea(doc.crop ?? canvas, imageSize);
      return flatten(layer, { crop: doc.crop, backdrop, rotation, flipX, flipY, scale: outputScale }, imageSize, format, {
        scale: captureScale,
        capture: shown ? { image: shown, area } : image ? { image, area } : null,
        image: backdropImageEl,
        borders,
        seeThrough,
        canvas,
        ...(fitCanvas ? { picture } : {}),
      });
    },
    [endNudges, assetsReady, stampsReady, doc.crop, backdrop, imageSize, canvas, picture, fitCanvas, captureScale, image, shownCapture, backdropImageEl, rotation, flipX, flipY, outputScale, borders, seeThrough],
  );

  const copy = useCallback(async (): Promise<boolean> => {
    try {
      await copyImage(await render("png"));
      setMessage("Copied to the clipboard.");
      return true;
    } catch (err) {
      setMessage(`Copy failed: ${errorText(err)}`);
      return false;
    }
  }, [render, setMessage]);

  const stepping = useRef(false);
  const stepCapture = useCallback(
    async (direction: Neighbour) => {
      if (stepping.current) return;
      flushSync(endNudges);
      if (!(direction === "newer" ? info?.hasNewer : info?.hasOlder)) return;
      stepping.current = true;
      const which = direction === "newer" ? "previous" : "next";
      let moved = false;
      try {
        if (!(await freeze())) {
          setMessage(`Could not save your edits, so the ${which} capture was not opened.`);
          return;
        }
        moved = (await editorStep(direction)) === "moved";
      } catch (err) {
        setMessage(`Could not open the ${which} capture: ${errorText(err)}`);
      } finally {
        stepping.current = false;
        if (moved) onMoved();
        else thaw();
      }
    },
    [endNudges, freeze, thaw, info, onMoved, setMessage],
  );

  const copyAndClose = useCallback(async () => {
    if (!(await copy())) return;
    try {
      await getCurrentWindow().close();
    } catch {
    }
  }, [copy]);

  const capturePath = info?.path ?? null;
  useEffect(() => {
    if (!capturePath) return;
    return watchShotText(capturePath, (id, text) =>
      setStoredFor(id !== null && text ? { path: capturePath, id, text } : null),
    );
  }, [capturePath]);
  const stored = storedFor !== null && storedFor.path === capturePath ? storedFor : null;

  const copyText = async () => {
    if (!stored) return;
    try {
      setMessage(`${textCopied(await copyShotText(stored.id))}.`);
    } catch (err) {
      setMessage(`Copy text failed: ${errorText(err)}`);
    }
  };

  const wordsFor = useRef<{ path: string; lines: Promise<OcrLine[]> } | null>(null);
  const captureWords = (): Promise<OcrLine[]> => {
    const path = capturePath ?? "";
    if (wordsFor.current?.path !== path) {
      const lines = editorWords();
      wordsFor.current = { path, lines };
      lines.catch(() => {
        if (wordsFor.current?.lines === lines) wordsFor.current = null;
      });
    }
    return wordsFor.current.lines;
  };
  const privateIds = privateFor !== null && privateFor.path === capturePath ? privateFor.ids : [];
  const privateBlurs = privateIds.some((id) => doc.shapes.some((shape) => shape.id === id)) ? privateIds : null;

  const addBlurs = (rects: Rect[]): string[] => {
    const shapes = blursFor(rects, drawStyle("blur"), imageSize ?? undefined);
    if (shapes.length > 0) {
      const latest = docRef.current;
      commit({ ...latest, shapes: [...latest.shapes, ...shapes] });
    }
    return shapes.map((shape) => shape.id);
  };

  const togglePrivate = async () => {
    if (findingPrivate || !image) return;
    if (privateBlurs) {
      const added = new Set(privateBlurs);
      const latest = docRef.current;
      const kept = latest.shapes.filter((shape) => !added.has(shape.id));
      if (kept.length !== latest.shapes.length) commit({ ...latest, shapes: kept });
      if (selectedId && added.has(selectedId)) setSelectedId(null);
      setNotice(null);
      return;
    }
    setFindingPrivate(true);
    try {
      const [lines, faces] = await Promise.allSettled([captureWords(), editorFaces()]);
      const text = lines.status === "fulfilled" ? findDetails(lines.value).map((detail) => detail.rects) : [];
      const people = faces.status === "fulfilled" ? faces.value.map((face) => [face]) : [];
      const found = [...text, ...people]
        .map((rects) => rectsThroughCuts(rects, docRef.current.cuts))
        .filter((rects) => rects.length > 0);
      const ids = addBlurs(found.flat());
      if (ids.length > 0) setPrivateFor({ path: capturePath, ids: [...privateIds, ...ids] });
      const report = privateReport({
        blurred: ids.length > 0 ? found.length : 0,
        ...(lines.status === "rejected" ? { textError: errorText(lines.reason) } : {}),
        ...(faces.status === "rejected" ? { facesError: errorText(faces.reason) } : {}),
      });
      setNotice({ ...report, ms: report.detail === undefined ? MESSAGE_MS : WARNING_MS });
    } catch (err) {
      setMessage(`Blur private details failed: ${errorText(err)}`);
    } finally {
      setFindingPrivate(false);
    }
  };

  const aiPending = aiSuggestions !== null && aiSuggestions.path === capturePath ? aiSuggestions.pending : null;
  const previewShapes = (pending: PendingSuggestion[], cuts: typeof doc.cuts) =>
    suggestionShapes(pending, { rect: drawStyle("rect"), arrow: drawStyle("arrow"), text: drawStyle("text") }, cuts, imageSize);
  const aiPreview = aiPending ? previewShapes(aiPending, doc.cuts) : null;

  const suggestAnnotations = async () => {
    const instruction = aiPrompt.trim();
    if (aiBusy || !instruction) return;
    const request = ++aiRequest.current;
    setAiBusy(true);
    setAiNeedsProvider(false);
    setAiMessage(null);
    try {
      const outcome = await requestAnnotations(instruction);
      if (request !== aiRequest.current) return;
      if (outcome.state === "needsProvider") {
        setAiNeedsProvider(true);
        return;
      }
      const pending = pendingSuggestions(outcome.suggestions);
      const shapes = previewShapes(pending, docRef.current.cuts);
      setAiSuggestions({ path: capturePath, pending });
      setAiMessage(suggestedMessage(shapes.length, outcome.skipped + outcome.suggestions.length - shapes.length, outcome.by));
    } catch (err) {
      if (request === aiRequest.current) setAiMessage(`Annotate with AI failed: ${errorText(err)}`);
    } finally {
      if (request === aiRequest.current) setAiBusy(false);
    }
  };

  const cancelSuggestions = () => {
    aiRequest.current += 1;
    setAiBusy(false);
    setAiMessage("Cancelled.");
  };

  const applyAiSuggestions = () => {
    if (!aiPending) return;
    const latest = docRef.current;
    const shapes = previewShapes(aiPending, latest.cuts);
    if (shapes.length === 0) return;
    commit(applySuggestions(latest, shapes));
    setAiSuggestions(null);
    setAiMessage(`Added ${shapes.length} ${shapes.length === 1 ? "shape" : "shapes"}. Undo removes them together.`);
  };

  const discardAiSuggestion = (id: string) =>
    setAiSuggestions((now) => (now ? { ...now, pending: now.pending.filter((item) => item.id !== id) } : now));

  const openAiSettings = () => {
    openMain("ai-settings").catch((err: unknown) => setMessage(`Could not open Settings: ${errorText(err)}`));
  };

  const blurWord = async (at: Point) => {
    try {
      const lines = await captureWords();
      const cuts = docRef.current.cuts;
      const word = wordAt(lines, pointBeforeCuts(at, cuts));
      if (word) addBlurs(rectsThroughCuts(findWord(lines, word), cuts));
    } catch (err) {
      setMessage(`Blur word failed: ${errorText(err)}`);
    }
  };

  const outside = useRef({ move: followDrag, up: onMouseUp });
  useEffect(() => {
    outside.current = { move: followDrag, up: onMouseUp };
  });
  useEffect(() => {
    const past = (handle: (event: MouseEvent) => void) => (event: MouseEvent) => {
      if (event.target instanceof Node && container.current?.contains(event.target)) return;
      stageRef.current?.setPointersPositions(event);
      handle(event);
    };
    const onMove = past((event) => outside.current.move(event));
    const onUp = past(() => outside.current.up());
    window.addEventListener("mousemove", onMove);
    window.addEventListener("mouseup", onUp);
    return () => {
      window.removeEventListener("mousemove", onMove);
      window.removeEventListener("mouseup", onUp);
    };
  }, []);

  const pin = async () => {
    try {
      await pinImage(await render("png"));
      setMessage("Pinned on top of other windows.");
    } catch (err) {
      setMessage(`Pin failed: ${errorText(err)}`);
    }
  };

  const exportAs = useStable(async () => {
    try {
      const stem = (info?.fileName ?? "capture.png").replace(/\.[^.]+$/, "");
      const chosen = await chooseExportFile(`${stem} annotated.png`, {
        filters: [
          { name: "PNG image", extensions: ["png"] },
          { name: "JPEG image", extensions: ["jpg", "jpeg"] },
          { name: "WebP image", extensions: ["webp"] },
          { name: "GIF image", extensions: ["gif"] },
          { name: "TIFF image", extensions: ["tif", "tiff"] },
          { name: "BMP image", extensions: ["bmp"] },
          { name: "PDF document", extensions: ["pdf"] },
        ],
      });
      if (!chosen) return;
      const target = exportTarget(chosen);
      await exportImage(target.path, await render(target.format));
      setMessage(`Exported to ${fileNameOf(target.path)}`, target.path);
    } catch (err) {
      setMessage(`Export failed: ${errorText(err)}`);
    }
  });

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Shift") setShiftHeld(true);
      const mod = event.ctrlKey || event.metaKey;
      if (mod && event.key === "Enter") {
        event.preventDefault();
        void copyAndClose();
        return;
      }
      if (!mod && takeCanvasKey(event)) return;
      const typing = isTyping(event.target);
      if (!event.defaultPrevented && !mod && !event.shiftKey && (event.key === "ArrowLeft" || event.key === "ArrowRight")) {
        const target = event.target;
        const inControl = target instanceof Element && (isControl(target) || target.closest("select, [role='dialog'], [role='menu']"));
        if (event.altKey || (!typing && pickedIds.length === 0 && !inControl)) {
          if (!typing || !IS_MAC) event.preventDefault();
          if (!typing) void stepCapture(event.key === "ArrowLeft" ? "newer" : "older");
          return;
        }
      }
      if (event.key === " " && !mod && canvasKeys.current === "on" && isButton(event.target)) return;
      if (typing || (isControl(event.target) && !mod && !event.altKey && (nudgeDelta(event.key, false) || event.key === " " || event.key === "Enter"))) return;
      const key = shortcutKey(event);
      const digit = shortcutDigit(event);
      const nudge = mod || event.altKey ? null : nudgeDelta(event.key, event.shiftKey);
      const swatch = mod || event.altKey || digit === null ? null : colorForKey(digit);
      if (mod && key === "z") {
        event.preventDefault();
        if (event.shiftKey) redoDoc();
        else undoDoc();
      } else if (mod && key === "y") {
        event.preventDefault();
        redoDoc();
      } else if (mod && key === "c") {
        event.preventDefault();
        void copy();
      } else if (mod && !event.altKey && key === "a") {
        event.preventDefault();
        selectAll();
      } else if (mod && !event.altKey && !event.shiftKey && key === "s") {
        event.preventDefault();
        if (image && !event.repeat) void exportAs();
      } else if (mod && !event.altKey && (key === "=" || key === "+" || key === "-")) {
        event.preventDefault();
        zoomBy(key === "-" ? 1 / ZOOM_STEP : ZOOM_STEP);
      } else if (mod && !event.altKey && digit === "0") {
        event.preventDefault();
        setView(null);
      } else if (mod && !event.altKey && digit === "1") {
        event.preventDefault();
        zoomToActual();
      } else if (mod && key === "d") {
        event.preventDefault();
        duplicateSelected();
      } else if (mod && !event.altKey && !event.shiftKey && key === "v") {
        event.preventDefault();
        void pasteImage();
      } else if (mod && event.altKey && (event.code === "BracketLeft" || event.code === "BracketRight" || "[]{}".includes(event.key))) {
        event.preventDefault();
        reorderSelected(event.code === "BracketRight" || event.key === "]" || event.key === "}" ? 1 : -1, event.shiftKey);
      } else if (mod && !event.altKey && (event.key === "[" || event.key === "]" || event.code === "BracketLeft" || event.code === "BracketRight")) {
        event.preventDefault();
        if (image) rotateBy(event.key === "[" || event.code === "BracketLeft" ? -1 : 1);
      } else if (nudge) {
        if (pickedIds.length === 0) return;
        event.preventDefault();
        nudgeSelected(nudge);
      } else if (event.key === "Delete" || event.key === "Backspace") {
        removeSelected();
      } else if (event.key === "Escape" && eyedropper) {
        stopEyedropper();
      } else if (event.key === "Escape") {
        setSelectedId(null);
        setDraft(null);
        setCropDrag(null);
        setCalloutDrag(null);
        setCutDrag(null);
        setMarquee(null);
        setPanel(null);
        setWheelAt(null);
      } else if (event.key === " ") {
        event.preventDefault();
        setSpaceHeld(true);
      } else if (!mod && !event.altKey && (key === "[" || key === "]")) {
        stepWidth(key === "[" ? -1 : 1);
      } else if (swatch) {
        changeStyle({ color: swatch });
      } else if (!mod && !event.altKey && key === "i") {
        if (!event.repeat && image) toggleEyedropper();
      } else if (!mod && !event.altKey) {
        const match = TOOLS.find((entry) => entry.key === key);
        if (!match || event.repeat) return;
        hold.current = { key, previous: tool, downAt: Date.now(), used: false };
        pickTool(match.tool);
        const focused = document.activeElement;
        if (focused === document.body || focused === container.current || railRef.current?.contains(focused)) {
          if (canvasKeys.current === "off") setCanvasKeys("ready");
          container.current?.focus({ preventScroll: true });
        }
      }
    };
    const endHold = () => {
      const held = hold.current;
      hold.current = null;
      if (held && releaseRestores(Date.now() - held.downAt, held.used)) restoreTool(held.previous);
    };
    const onKeyUp = (event: KeyboardEvent) => {
      if (event.key === " ") setSpaceHeld(false);
      if (event.key === "Shift") setShiftHeld(false);
      if (hold.current?.key === shortcutKey(event)) endHold();
    };
    const onBlur = () => {
      endHold();
      setShiftHeld(false);
      setSpaceHeld(false);
    };
    window.addEventListener("keydown", onKeyDown);
    window.addEventListener("keyup", onKeyUp);
    window.addEventListener("blur", onBlur);
    return () => {
      window.removeEventListener("keydown", onKeyDown);
      window.removeEventListener("keyup", onKeyUp);
      window.removeEventListener("blur", onBlur);
    };
  }, [undoDoc, redoDoc, copy, copyAndClose, stepCapture, removeSelected, duplicateSelected, nudgeSelected, reorderSelected, pasteImage, pickedIds, selectAll, exportAs, zoomBy, zoomToActual, setSelectedId, changeStyle, stepWidth, pickTool, restoreTool, tool, image, rotateBy, eyedropper, stopEyedropper, toggleEyedropper, takeCanvasKey, setCanvasKeys]);

  useEffect(() => {
    let unlisten: (() => void) | null = null;
    let gone = false;
    const onDrop = async (paths: string[], at: { x: number; y: number }) => {
      const { view: shownView, imageSize: captureSize } = placing.current;
      if (!captureSize) return;
      const box = container.current?.getBoundingClientRect();
      const ratio = window.devicePixelRatio || 1;
      const shown = {
        x: (at.x / ratio - (box?.left ?? 0) - shownView.x) / shownView.scale,
        y: (at.y / ratio - (box?.top ?? 0) - shownView.y) / shownView.scale,
      };
      let offset = 0;
      for (const path of paths) {
        try {
          const src = await addImageFile(path);
          const by = offset;
          offset += DROP_FAN;
          await addImage(src, (size, on) => imageAt(src, size, { x: shown.x + by, y: shown.y + by }, on));
        } catch (err) {
          setMessage(`Could not add ${fileNameOf(path)}: ${errorText(err)}`);
        }
      }
    };
    let listening: Promise<() => void>;
    try {
      listening = getCurrentWebview().onDragDropEvent((event) => {
        if (event.payload.type === "drop") void onDrop(event.payload.paths, event.payload.position);
      });
    } catch (err) {
      listening = Promise.reject(err);
    }
    listening
      .then((stop) => {
        if (gone) stop();
        else unlisten = stop;
      })
      .catch(() => undefined);
    return () => {
      gone = true;
      unlisten?.();
    };
  }, [addImage, setMessage]);

  useEffect(() => {
    railRef.current?.querySelector('[aria-pressed="true"]')?.scrollIntoView?.({ block: "nearest" });
  }, [tool, size.height]);

  const error = annotations.error ?? imageError;
  const cropShown = (cropDrag && shownCanvas ? cropDragBox(cropDrag, shownCanvas) : null) ?? cropEdit ?? shownCrop;
  const stripShown = cutDrag && shownSize ? cutStripBox(cutDrag, shownSize) : null;
  const crop = cropShown ? shownToCapture(cropShown) : null;
  const drag = (shape: Shape, { lead: led, by }: { lead: string | null; by: Point }): Shape =>
    (led === null ? nudgeShapes : dragShapes)({ ...doc, shapes: [shape] }, [shape.id], by).shapes[0];
  const placed = doc.shapes.map((shape) => {
    if (draggedBy && redrawn.has(shape.id)) return drag(shape, draggedBy);
    if (bending?.id === shape.id) return bending;
    if (spotting?.id === shape.id) return spotting;
    if (tailing?.id === shape.id) return tailing;
    if (moving?.id === shape.id && !("points" in shape) && shape.type !== "callout") return transformShape(shape, moving.transform);
    return shape;
  });
  const spotLens = selected?.type === "magnify" && editable ? (spotting?.id === selected.id ? spotting : selected) : null;
  const tailBase =
    selected?.type === "callout" && editable
      ? moving?.id === selected.id
        ? (transformShape(selected, moving.transform) as CalloutShape)
        : selected
      : null;
  const outlined = marquee
    ? doc.shapes.filter((shape) => marqueeIds.includes(shape.id) || pickedIds.includes(shape.id))
    : pickedIds.length > 1
      ? pickedShapes
      : [];
  const visibleArea = tool === "crop" || tool === "cut" ? canvas : (doc.crop ?? canvas);
  const fadedIds = draft
    ? [draft.id]
    : selectedId || settling
      ? pickedIds
      : visibleArea && pickedIds.length > 0
        ? placed.filter((shape) => pickedSet.has(shape.id) && reachesOut(shape, visibleArea, rotation)).map((shape) => shape.id)
        : [];
  const pickedBoxes = useMemo(
    () => (settling ? new Map(pickedShapes.map((shape) => [shape.id, drawnBox(shape, rotation)])) : null),
    [settling, pickedShapes, rotation],
  );
  const pastWhileMoved = useStable((id: string) => {
    const box = pickedBoxes?.get(id);
    const by = setMove.current?.by;
    return Boolean(box && by && visibleArea && leaves({ ...box, x: box.x + by.x, y: box.y + by.y }, visibleArea));
  });
  const pastEdge = useMemo(
    () => {
      if (!imageSize || !canvas || fitCanvas || doc.crop) return false;
      const kept = grow(canvas, fitMargin(imageSize));
      return docShapes.some((shape) => !LEFT_OUT.has(shape.type) && reachesOut(shape, kept, docRotation));
    },
    [imageSize, canvas, fitCanvas, doc.crop, docShapes, docRotation],
  );
  const edgeHint = pastEdge && annotations.canUndo && !hintSeen && !textDraft && !message;
  useEffect(() => {
    if (!edgeHint) return;
    const timer = window.setTimeout(() => setHintSeen(true), HINT_MS);
    return () => window.clearTimeout(timer);
  }, [edgeHint]);
  const selectedBox = pointerSelected && sprite && capturePointer ? pointerBox(sprite, capturePointer) : selected ? shapeBox(selected, rotation) : null;
  const handlePadding = selectedBox ? handleGap(selectedBox, currentView.scale) : 0;
  const outOfSight = Boolean(selected && visibleArea && isOutside(drawnBox(selected, rotation), visibleArea));
  const tailShown = tailBase && tailing?.id === tailBase.id ? tailing : tailBase;
  const calloutPreview = (() => {
    const shownCorner = calloutDrag?.end ?? (textDraft?.tail ? textDraft.at : null);
    const tip = calloutDrag?.tip ?? textDraft?.tail;
    if (!shownCorner || !tip) return null;
    const corner = imageSize ? toCapture(shownCorner, imageSize, orientation) : shownCorner;
    return [tip.x, tip.y, corner.x, corner.y];
  })();
  const inPlace = draft?.type === "highlighter" || draft?.type === "spotlight" || draft?.type === "blur";
  const shapes = draft && inPlace ? [...placed, draft] : placed;
  const handleBase =
    hasLineHandles(selected) && editable
      ? moving?.id === selected.id
        ? (transformShape(selected, moving.transform) as LineShape)
        : selected
      : null;
  const dim = useSpotlightDim(imageSize, shapes);
  const inside = editable && tool === "select" ? insides(shapes, selectedId) : [];
  const hitBand = hitBandAt(currentView.scale);
  const framed = frame?.layout ? { bounds: frame.bounds, layout: frame.layout } : null;
  const shadow = frame?.layout?.shadow && frame.picture ? { ...frame.layout.shadow, picture: frame.picture } : null;
  const shadowX = shadow && framed ? shadowShift(shadow.picture.x - framed.bounds.x + shadow.picture.width, shadow.blur) : 0;
  const openEdge = frame && imageSize && paint.length === 0 && reachesPast(frame.area, imageSize, orientation) ? frame.bounds : null;
  const output = outputBase ? scaledSize(outputBase, outputScale) : null;

  const boxOptions = optionsFor === "rect" || optionsFor === "ellipse";
  const fillOn = lead?.type === "rect" || lead?.type === "ellipse" ? Boolean(lead.fill) : Boolean(style.fill);
  const shownLook = textLook(lead?.type === "text" ? lead : style);
  const calloutFilled = lead?.type === "callout" ? Boolean(lead.background) : Boolean(style.background);
  const lensZoom = lead?.type === "magnify" ? lead.zoom : (style.zoom ?? 2);
  const lens = (lead?.type === "magnify" ? lead.lens : style.lens) ?? "round";
  const lensLine = Boolean(lead?.type === "magnify" ? lead.line : style.lensLine);

  const draftLook = ((): DraftLook | null => {
    if (!textDraft) return null;
    const editing = textDraft.id ? doc.shapes.find((shape) => shape.id === textDraft.id) : undefined;
    if (editing?.type === "text") return { kind: "text", color: editing.color, fontSize: editing.fontSize, look: textLook(editing) };
    if (editing?.type === "callout") {
      return { kind: "callout", color: editing.color, fontSize: editing.fontSize, look: editing.background ? "pill" : "plain" };
    }
    if (editing?.type === "stamp") return { kind: "keycap", color: editing.color ?? style.color, fontSize: editing.size * KEYCAP_FONT, look: "plain" };
    if (textDraft.keycap) return { kind: "keycap", color: style.color, fontSize: drawnSize("stamp") * KEYCAP_FONT, look: "plain" };
    if (textDraft.tail) return { kind: "callout", color: style.color, fontSize: drawnSize("callout"), look: style.background ? "pill" : "plain" };
    return { kind: "text", color: style.color, fontSize: drawnSize("text"), look: textLook(style) };
  })();

  useEffect(() => {
    let frameId = 0;
    const draw = () => {
      const layer = contentRef.current;
      if (!clearParts || !frame?.layout || !imageSize || !picture || !layer) {
        setShadowShape(null);
        return;
      }
      try {
        const area = exportArea(picture, imageSize, currentView, orientation);
        const draw = () => layer.toCanvas({ ...area, pixelRatio: 1 });
        const content = fitCanvas ? drawPictures(layer, draw) : draw();
        setShadowShape(shadowPlate(content, content, frame.layout.radius * currentView.scale));
      } catch {
        setShadowShape(null);
      }
    };
    frameId = window.requestAnimationFrame(draw);
    return () => window.cancelAnimationFrame(frameId);
  }, [clearParts, frame, imageSize, picture, fitCanvas, doc, assetImages, image, currentView, orientation]);

  const bar = barLayout(useWindowWidth());
  const { slot, content: slotContent, folded } = useFold(
    [window.innerWidth, optionsFor, favorites?.length ?? 0, Boolean(doc.crop), tool === "arrow", shownBlur].join("|"),
  );

  const cropHoldsCanvas = Boolean(doc.crop) && !doc.fitCanvas;
  const extras = (
    <>
      <div className="bar-group" role="group" aria-label="Order">
        <ExtraButton
          label="Bring forward"
          title={`Bring forward (${keys(`${ORDER_KEYS}+]`)})`}
          keys={keys(`${ORDER_KEYS}+]`)}
          icon={<BringForwardIcon />}
          disabled={forward === doc}
          onClick={(event) => reorderSelected(1, event.shiftKey)}
        />
        <ExtraButton
          label="Send backward"
          title={`Send backward (${keys(`${ORDER_KEYS}+[`)})`}
          keys={keys(`${ORDER_KEYS}+[`)}
          icon={<SendBackwardIcon />}
          disabled={backward === doc}
          onClick={(event) => reorderSelected(-1, event.shiftKey)}
        />
        <ExtraButton
          label="Bring to front"
          title={`Bring to front (${keys(`${ALL_ORDER_KEYS}+]`)})`}
          keys={keys(`${ALL_ORDER_KEYS}+]`)}
          icon={<BringToFrontIcon />}
          disabled={forward === doc}
          onClick={() => reorderSelected(1, true)}
        />
        <ExtraButton
          label="Send to back"
          title={`Send to back (${keys(`${ALL_ORDER_KEYS}+[`)})`}
          keys={keys(`${ALL_ORDER_KEYS}+[`)}
          icon={<SendToBackIcon />}
          disabled={backward === doc}
          onClick={() => reorderSelected(-1, true)}
        />
      </div>
      <div className="bar-group" role="group" aria-label="Captured pointer">
        <ExtraButton
          label="Pointer"
          title={!capturePointer ? "This capture has no pointer" : capturePointer.shown ? "Hide the pointer" : "Show the pointer"}
          icon={<PointerIcon />}
          disabled={!capturePointer}
          pressed={capturePointer?.shown ?? false}
          onClick={togglePointer}
        />
        <ExtraButton
          label="Pointer look"
          title="Swap the pointer for an arrow, hand or text pointer"
          icon={<ChevronDownIcon />}
          disabled={!capturePointer}
          open={panel === "look"}
          onClick={() => togglePanel("look")}
        />
      </div>
      <div className="bar-group" role="group" aria-label="Orientation">
        <ExtraButton label="Rotate left" title={`Rotate left (${keys("Mod+[")})`} keys={keys("Mod+[")} icon={<RotateLeftIcon />} disabled={!image} onClick={() => rotateBy(-1)} />
        <ExtraButton label="Rotate right" title={`Rotate right (${keys("Mod+]")})`} keys={keys("Mod+]")} icon={<RotateRightIcon />} disabled={!image} onClick={() => rotateBy(1)} />
        <ExtraButton
          label="Flip horizontal"
          icon={<FlipHorizontalIcon />}
          disabled={!image}
          pressed={orientation.flipX}
          onClick={() => reorient(flip(orientation, "x"))}
        />
        <ExtraButton
          label="Flip vertical"
          icon={<FlipVerticalIcon />}
          disabled={!image}
          pressed={orientation.flipY}
          onClick={() => reorient(flip(orientation, "y"))}
        />
      </div>
      <div className="bar-group" role="group" aria-label="Capture">
        <ExtraButton label="Resize" icon={<ResizeIcon />} disabled={!image} open={panel === "resize"} on={outputScale !== 1} onClick={() => togglePanel("resize")} />
        <ExtraButton
          label="Fit canvas"
          title={cropHoldsCanvas ? "Reset the crop to fit the canvas to annotations" : "Fit canvas to annotations: make room for what lies past the edge"}
          icon={<FitCanvasIcon />}
          disabled={!image || cropHoldsCanvas}
          pressed={Boolean(doc.fitCanvas)}
          onClick={() => {
            commit(withFitCanvas(doc, !doc.fitCanvas));
            setPanel(null);
          }}
        />
        {stored && hasShotText(stored.text) && (
          <ExtraButton label="Copy text" title="Copy the text in the capture" icon={<CopyTextIcon />} onClick={() => void copyText()} />
        )}
        {!aiOff && (
          <ExtraButton
            label="Annotate with AI"
            title="Describe boxes, arrows and labels for your AI provider to suggest"
            icon={<SparkleIcon />}
            disabled={!image}
            open={panel === "ai"}
            on={Boolean(aiPreview && aiPreview.length > 0)}
            onClick={() => togglePanel("ai")}
          />
        )}
      </div>
    </>
  );

  const customActive = !COLORS.includes(shownColor) && !favorites?.includes(shownColor);
  const widthControl = width && (
    <WidthControl
      kind={width}
      value={shownWidth}
      color={shownColor}
      onChange={changeWidth}
    />
  );

  return (
    <main className="editor" data-testid="editor" data-ready={image ? "true" : "false"}>
      <div className="editor-topbar annotate-bar" role="toolbar" aria-label="Style and actions">
        <div className="bar-options" ref={slot}>
          <div className="bar-options-content" ref={slotContent}>
            {optionsFor === "stamp" && (
              <StampPicker value={shownStamp} color={(lead?.type === "stamp" ? lead.color : undefined) ?? style.color} onPick={pickStampId} />
            )}
            {!colourless && (
              <Fold
                folded={folded.colours}
                label="Colours"
                shown={
                  <>
                    <span className="swatch-shown" style={{ background: shownColor }} />
                    <ChevronDownIcon />
                  </>
                }
              >
                <div className="bar-group colour-group" role="group" aria-label="Colour">
                  {COLORS.map((color) => (
                    <button
                      key={color}
                      type="button"
                      className="swatch"
                      style={{ background: color }}
                      aria-label={`Colour ${color}`}
                      aria-pressed={shownColor === color}
                      onClick={() => changeStyle({ color })}
                    />
                  ))}
                  {favorites?.map((color) => (
                    <button
                      key={color}
                      type="button"
                      className="swatch favorite"
                      style={{ background: color }}
                      aria-label={`Favourite colour ${color}`}
                      title={`${color} (right-click to remove)`}
                      aria-pressed={shownColor === color}
                      onClick={() => changeStyle({ color })}
                      onContextMenu={(event) => {
                        event.preventDefault();
                        removeFavorite(color);
                      }}
                    />
                  ))}
                  <button
                    type="button"
                    className="swatch add-favorite"
                    aria-label="Save colour as favourite"
                    title={
                      favorites && favorites.length >= MAX_FAVORITE_COLORS
                        ? `Up to ${MAX_FAVORITE_COLORS} favourites: right-click one to remove it`
                        : "Save this colour as a favourite"
                    }
                    disabled={!favorites || !canSaveFavorite(favorites, shownColor)}
                    onClick={saveFavorite}
                  >
                    +
                  </button>
                  <input
                    className={`swatch custom${customActive ? " active" : ""}`}
                    aria-label="Custom colour"
                    title={customActive ? `Custom colour ${shownColor}` : "Custom colour"}
                    type="color"
                    value={shownColor}
                    onChange={(event) => changeStyle({ color: event.target.value }, preview)}
                    onClick={settle}
                    onBlur={settle}
                  />
                  <button
                    type="button"
                    className="icon-button"
                    aria-label="Pick colour from capture"
                    title="Pick a colour from the capture (I)"
                    aria-pressed={eyedropper}
                    disabled={!image}
                    onClick={toggleEyedropper}
                  >
                    <EyedropperIcon />
                  </button>
                </div>
              </Fold>
            )}
            {optionsFor !== "blur" && widthControl}
            {(optionsFor === "arrow" || tool === "arrow") && (
              <ArrowStylePicker
                value={lead?.type === "arrow" ? arrowStyle(lead.arrowStyle) : nextArrowStyle}
                compact={folded.options}
                onPick={(preset) => {
                  if (lead?.type === "arrow") restyleSelected({ arrowStyle: preset });
                  else setNextArrowStyle(preset);
                }}
              />
            )}
            {boxOptions && (
              <div className="bar-group">
                <button type="button" className="icon-button" aria-label="Fill" title="Fill the shape" aria-pressed={fillOn} onClick={() => changeStyle({ fill: !fillOn })}>
                  <FillIcon />
                </button>
              </div>
            )}
            {optionsFor === "text" && (
              <Fold folded={folded.options} label="Text styles" shown={<FoldValue text={TEXT_LOOKS.find(({ look }) => look === shownLook)?.label} />}>
                <div className="bar-group segmented" role="group" aria-label="Text style">
                  {TEXT_LOOKS.map(({ look, label, title }) => (
                    <button key={look} type="button" title={title} aria-pressed={shownLook === look} onClick={() => changeStyle(textLookStyle(look))}>
                      {label}
                    </button>
                  ))}
                </div>
              </Fold>
            )}
            {optionsFor === "callout" && (
              <div className="bar-group">
                <button
                  type="button"
                  className="icon-button"
                  aria-label="Text background"
                  title="Fill the bubble with the colour"
                  aria-pressed={calloutFilled}
                  onClick={() => changeStyle({ background: !calloutFilled })}
                >
                  <TextBackgroundIcon />
                </button>
              </div>
            )}
            {optionsFor === "blur" && (
              <Fold folded={folded.options} label="Blur styles" shown={<FoldValue text={BLUR_MODES.find(({ mode }) => mode === shownBlur)?.label} />}>
                <div className="bar-group segmented" role="group" aria-label="Blur style">
                  {BLUR_MODES.map(({ mode, label }) => (
                    <button key={mode} type="button" aria-pressed={shownBlur === mode} onClick={() => changeStyle({ blurMode: mode })}>
                      {label}
                    </button>
                  ))}
                </div>
              </Fold>
            )}
            {optionsFor === "blur" && widthControl}
            {optionsFor === "magnify" && (
              <Fold folded={folded.options} label="Lens" shown={<FoldValue text={`${lensZoom}x`} />}>
                <div className="bar-group segmented" role="group" aria-label="Lens shape">
                  {(["round", "square"] as const).map((value) => (
                    <button key={value} type="button" aria-pressed={lens === value} onClick={() => changeStyle({ lens: value })}>
                      {value === "round" ? "Round" : "Square"}
                    </button>
                  ))}
                </div>
                <div className="bar-group segmented" role="group" aria-label="Lens zoom">
                  {[2, 3, 4, 5, 6].map((zoom) => (
                    <button key={zoom} type="button" aria-pressed={lensZoom === zoom} onClick={() => changeStyle({ zoom })}>
                      {zoom}x
                    </button>
                  ))}
                </div>
                <div className="bar-group">
                  <button type="button" aria-pressed={lensLine} onClick={() => changeStyle({ lensLine: !lensLine })}>
                    Line to spot
                  </button>
                </div>
              </Fold>
            )}
            {optionsFor === "crop" && (
              <Fold folded={folded.options} label="Crop ratios" shown={<FoldValue text={CROP_ASPECTS.find(({ aspect }) => aspect === cropAspect)?.label} />}>
                <div className="bar-group segmented" role="group" aria-label="Crop ratio">
                  {CROP_ASPECTS.map(({ aspect, label }) => (
                    <button key={aspect} type="button" aria-pressed={cropAspect === aspect} onClick={() => pickCropAspect(aspect)}>
                      {label}
                    </button>
                  ))}
                </div>
              </Fold>
            )}
            {optionsFor === "crop" && doc.crop && (
              <div className="bar-group">
                <button type="button" className="text-button" onClick={() => commit({ ...doc, crop: null })} title="Show the whole capture again">
                  <CropResetIcon />
                  Reset crop
                </button>
              </div>
            )}
            {optionsFor === "cut" && (
              <Fold folded={folded.options} label="Strips" shown={<FoldValue text={STRIP_DIRECTIONS.find(({ direction }) => direction === cutDirection)?.label} />}>
                <div className="bar-group segmented" role="group" aria-label="Strip direction">
                  {STRIP_DIRECTIONS.map(({ direction, label }) => (
                    <button key={direction} type="button" aria-pressed={cutDirection === direction} onClick={() => setCutDirection(direction)}>
                      {label}
                    </button>
                  ))}
                </div>
                <div className="bar-group segmented" role="group" aria-label="Cut edge">
                  {CUT_EDGES.map(({ edge, label }) => (
                    <button key={edge} type="button" aria-pressed={cutEdge === edge} onClick={() => setCutEdge(edge)}>
                      {label}
                    </button>
                  ))}
                </div>
                <div className="bar-group">
                  <button
                    type="button"
                    className="text-button"
                    onClick={restoreCuts}
                    disabled={!doc.cuts?.length}
                    title="Put back every strip that was cut out"
                  >
                    <RestoreStripsIcon />
                    Restore strips
                  </button>
                </div>
              </Fold>
            )}
          </div>
        </div>
        <div className="bar-actions">
          <div className="bar-group">
            <button type="button" className="icon-button" onClick={undoDoc} disabled={!annotations.canUndo} aria-label="Undo" title={`Undo (${keys("Mod+Z")})`}>
              <UndoIcon />
            </button>
            <button type="button" className="icon-button" onClick={redoDoc} disabled={!annotations.canRedo} aria-label="Redo" title={`Redo (${REDO_KEYS})`}>
              <RedoIcon />
            </button>
            <button type="button" className="icon-button" onClick={removeSelected} disabled={pickedIds.length === 0} aria-label="Delete" title="Delete (Del)">
              <TrashIcon />
            </button>
          </div>
          <div
            className="bar-group more-anchor"
            ref={moreRef}
            onKeyDown={(event) => {
              if (event.key !== "Escape") return;
              closeToOpener(event.currentTarget, () => setPanel(null));
            }}
          >
            {bar.extras ? (
              extras
            ) : (
              <>
                <button
                  type="button"
                  className="icon-button"
                  aria-label="More"
                  title="More: order, pointer, rotate, resize and fit canvas"
                  aria-haspopup="dialog"
                  aria-expanded={panel === "more"}
                  data-on={outputScale !== 1 || doc.fitCanvas || (aiPreview && aiPreview.length > 0) ? "true" : undefined}
                  onClick={() => togglePanel("more")}
                >
                  <MoreIcon />
                </button>
                {panel === "more" && (
                  <FoldPanel label="More" className="more-panel">
                    {extras}
                  </FoldPanel>
                )}
              </>
            )}
            {panel === "look" && captured && capturePointer && (
              <FoldPanel className="pointer-panel" label="Pointer look">
                <div className="pointer-looks" role="group" aria-label="Looks">
                  <button type="button" aria-pressed={!capturePointer.look} onClick={() => pickPointerLook(null)}>
                    <img src={`data:image/png;base64,${captured.image}`} alt="" />
                    Captured
                  </button>
                  {POINTER_LOOKS.map((look) => (
                    <button key={look} type="button" aria-pressed={capturePointer.look === look} onClick={() => pickPointerLook(look)}>
                      <img src={builtInImage(look, 1)} alt="" />
                      {LOOK_LABELS[look]}
                    </button>
                  ))}
                </div>
                <p className="resize-note">The new look points where the pointer pointed.</p>
              </FoldPanel>
            )}
            {panel === "resize" && outputBase && <ResizePanel output={outputBase} scale={outputScale} onCommit={commitScale} />}
            {panel === "ai" && (
              <AiAnnotatePanel
                prompt={aiPrompt}
                onPrompt={setAiPrompt}
                busy={aiBusy}
                needsProvider={aiNeedsProvider}
                message={aiMessage}
                suggestions={aiPreview}
                onSuggest={() => void suggestAnnotations()}
                onCancel={cancelSuggestions}
                onApply={applyAiSuggestions}
                onDiscard={discardAiSuggestion}
                onDiscardAll={() => setAiSuggestions(null)}
                onOpenSettings={openAiSettings}
              />
            )}
          </div>
          <div
            className="bar-group backdrop-anchor"
            ref={backdropRef}
            onKeyDown={(event) => {
              if (event.key !== "Escape") return;
              closeToOpener(event.currentTarget, () => setPanel(null));
            }}
          >
            <button
              type="button"
              className={bar.labels ? "text-button" : "icon-button"}
              aria-label="Backdrop"
              title="Backdrop"
              aria-haspopup="dialog"
              aria-expanded={panel === "backdrop"}
              data-on={backdrop ? "true" : undefined}
              onClick={() => {
                if (panel !== "backdrop") refreshPresets();
                togglePanel("backdrop");
              }}
            >
              <BackdropIcon />
              {bar.labels && "Backdrop"}
            </button>
            {panel === "backdrop" && (
              <BackdropPanel
                backdrop={backdrop}
                start={lastBackdrop}
                onPreview={previewBackdrop}
                onCommit={commitBackdrop}
                onPickImage={chooseBackdropImage}
                presets={presets}
                onSavePreset={() => void savePreset()}
                onPresetsChange={changePresets}
              />
            )}
            <button
              type="button"
              className={bar.labels ? "text-button" : "icon-button"}
              onClick={() => void togglePrivate()}
              disabled={!image || findingPrivate}
              aria-label="Blur private details"
              aria-pressed={privateBlurs !== null}
              aria-busy={findingPrivate}
              data-on={privateBlurs !== null ? "true" : undefined}
              title="Blur emails, phone numbers, card numbers, addresses and faces. Found on this computer."
            >
              <PrivateIcon />
              {bar.labels && "Blur private details"}
            </button>
          </div>
          <div className="bar-group">
            <button type="button" className="icon-button" onClick={() => void pin()} disabled={!image} aria-label="Pin" title="Pin on top of other windows">
              <PinIcon />
            </button>
            <button
              type="button"
              className="icon-button"
              onClick={() => void copy()}
              disabled={!image}
              aria-label="Copy"
              title={`Copy (${keys("Mod+C")}) · Copy and close (${keys("Mod+Enter")})`}
            >
              <CopyIcon />
            </button>
            <button
              type="button"
              className={bar.exportLabel ? "text-button primary" : "icon-button primary"}
              onClick={() => void exportAs()}
              disabled={!image}
              aria-label="Export…"
              title={`Export (${keys("Mod+S")})`}
            >
              <ExportIcon />
              {bar.exportLabel && "Export…"}
            </button>
          </div>
        </div>
      </div>
      <div className="editor-body">
        <div ref={railRef} className="editor-rail" role="toolbar" aria-label="Annotation tools" aria-orientation="vertical">
          {TOOLS.map(({ tool: entry, label, key, group }, i) => (
            <Fragment key={entry}>
              {i > 0 && TOOLS[i - 1].group !== group && <span className="rail-separator" role="separator" />}
              <button
                type="button"
                className="icon-button"
                aria-label={label}
                aria-pressed={tool === entry}
                title={`${label} (${key.toUpperCase()})`}
                onClick={() => pickTool(entry)}
              >
                <ToolIcon tool={entry} />
              </button>
            </Fragment>
          ))}
        </div>
        <div
          ref={container}
          className={`editor-canvas tool-${panning ? "pan" : tool}${eyedropper && !panning ? " picking" : ""}`}
          role="application"
          aria-label="Canvas"
          tabIndex={0}
          onContextMenu={onContextMenu}
          onMouseLeave={() => setDropperAt(null)}
        >
          {error && <p className="editor-error">{error}</p>}
          {image && (
            <Stage
              ref={stageRef}
              width={size.width}
              height={size.height}
              scaleX={currentView.scale}
              scaleY={currentView.scale}
              x={currentView.x}
              y={currentView.y}
              draggable={panning}
              onDragEnd={(event) => {
                if (event.target === stageRef.current) {
                  setView({ scale: currentView.scale, x: event.target.x(), y: event.target.y() });
                }
              }}
              onMouseDown={onMouseDown}
              onMouseMove={onMouseMove}
              onMouseUp={onMouseUp}
              onWheel={onWheel}
            >
              <Layer name="backdrop" listening={false}>
                {openEdge && (
                  <KonvaRect
                    name="canvas-edge"
                    {...grow(openEdge, 0.5 / currentView.scale)}
                    fill="rgba(255, 255, 255, 0.04)"
                    stroke="rgba(255, 255, 255, 0.3)"
                    strokeWidth={1 / currentView.scale}
                  />
                )}
                {framed && (
                  <>
                    {paint.map((layer, i) => (
                      <PaintNode key={i} layer={layer} bounds={framed.bounds} blurred={blurredFill} image={backdropImageEl} />
                    ))}
                    {shadow && clearParts && shadowShape && (
                      <Group name="backdrop-shadow" clipX={framed.bounds.x} clipY={framed.bounds.y} clipWidth={framed.bounds.width} clipHeight={framed.bounds.height}>
                        <KonvaImage
                          image={shadowShape}
                          {...shadow.picture}
                          x={shadow.picture.x - shadowX}
                          shadowColor="#000000"
                          shadowBlur={shadow.blur}
                          shadowOffsetX={shadowX}
                          shadowOffsetY={shadow.offsetY}
                          shadowOpacity={shadow.opacity}
                        />
                      </Group>
                    )}
                    {shadow && !clearParts && shadowCaster && (
                      <KonvaImage
                        name="backdrop-shadow"
                        image={shadowCaster}
                        {...shadow.picture}
                        cornerRadius={framed.layout.radius}
                        shadowColor="#000000"
                        shadowBlur={shadow.blur}
                        shadowOffsetY={shadow.offsetY}
                        shadowOpacity={shadow.opacity}
                      />
                    )}
                    {shadow && !clearParts && !shadowCaster && (
                      <KonvaRect
                        {...shadow.picture}
                        cornerRadius={framed.layout.radius}
                        fill="#000000"
                        shadowColor="#000000"
                        shadowBlur={shadow.blur}
                        shadowOffsetY={shadow.offsetY}
                        shadowOpacity={shadow.opacity}
                      />
                    )}
                  </>
                )}
              </Layer>
              <Layer
                ref={contentRef}
                listening={!settling}
                clipFunc={clipToArea}
              >
                <Group name="oriented" {...groupAttrs}>
                  <Group name={ROUNDED} clipFunc={round}>
                    <CaptureNode image={image} listening={tool === "select"} />
                  </Group>
                  {inside.map((shape) => (
                    <ShapeInside key={shape.id} shape={shape} onSelect={pickShape} onMove={moveInside} onChange={changeShape} />
                  ))}
                  {sprite && capturePointer?.shown && pointerImage && (
                    <KonvaImage
                      id={POINTER_ID}
                      name="annotation captured-pointer"
                      image={pointerImage}
                      {...pointerBox(sprite, capturePointer)}
                      draggable={editable}
                      listening={editable}
                      onMouseDown={() => setSelectedId(POINTER_ID)}
                      onTap={() => setSelectedId(POINTER_ID)}
                      onDragMove={(event: Konva.KonvaEventObject<DragEvent>) => holdPointerNode(event.target)}
                      onDragEnd={(event: Konva.KonvaEventObject<DragEvent>) => {
                        event.cancelBubble = true;
                        commitPointerNode(event.target);
                      }}
                      onTransformEnd={(event: Konva.KonvaEventObject<Event>) => commitPointerNode(event.target)}
                    />
                  )}
                  <Group name={ROUNDED} clipFunc={round}>
                    <SpotlightDim dim={dim} />
                  </Group>
                  {shapes.map((shape) => (
                    <ShapeNode
                      key={shape.id}
                      shape={shape}
                      image={image}
                      assets={assetImages}
                      stampImages={stampImages}
                      step={steps.get(shape.id)}
                      dim={shape.type === "blur" ? dim : undefined}
                      round={round}
                      editable={editable && shape !== draft}
                      hitBand={hitBand}
                      hidden={shape.id === editingId}
                      drafting={shape === draft || (settling && shape.type === "blur" && pickedSet.has(shape.id))}
                      orientation={oriented ? orientation : undefined}
                      onSelect={pickShape}
                      onChange={changeShape}
                      onMove={moveShapeLive}
                      onEditText={editText}
                    />
                  ))}
                  {aiPreview && aiPreview.length > 0 && (
                    <Group name="ai-preview" opacity={0.6} listening={false}>
                      {aiPreview.map((shape) => (
                        <ShapeNode
                          key={shape.id}
                          shape={shape}
                          image={image}
                          assets={assetImages}
                          stampImages={stampImages}
                          editable={false}
                          orientation={oriented ? orientation : undefined}
                          onSelect={ignore}
                          onChange={ignore}
                          onEditText={ignore}
                        />
                      ))}
                    </Group>
                  )}
                  {calloutPreview && (
                    <Line
                      name="callout-preview"
                      points={calloutPreview}
                      stroke={style.color}
                      strokeWidth={2 / currentView.scale}
                      dash={[6 / currentView.scale, 4 / currentView.scale]}
                      listening={false}
                    />
                  )}
                </Group>
              </Layer>
              <Layer ref={draftRef} name="draft" listening={false} clipFunc={clipToArea}>
                {draft && !inPlace && (
                  <Group {...groupAttrs}>
                    <ShapeNode
                      shape={draft}
                      image={image}
                      editable={false}
                      orientation={oriented ? orientation : undefined}
                      onSelect={ignore}
                      onChange={ignore}
                      onEditText={ignore}
                    />
                  </Group>
                )}
              </Layer>
              <Layer>
                {frame && fadedIds.length > 0 && (
                  <Outside ids={fadedIds} area={frame.area} radius={areaRadius} content={contentRef} draft={draftRef} shown={settling ? pastWhileMoved : undefined} />
                )}
                {crop && cropShown && canvas && (tool === "crop" || tool === "cut") && (
                  <>
                  <Group name="oriented-crop" {...groupAttrs}>
                    {spotlightDim(canvas, [crop]).map((rect, i) => (
                      <KonvaRect key={i} {...rect} fill="black" opacity={0.5} listening={false} />
                    ))}
                  </Group>
                  <KonvaRect
                    ref={cropBoxRef}
                    name={CROP_BOX}
                    {...cropShown}
                    fill="rgba(0, 0, 0, 0)"
                    stroke="#ffffff"
                    strokeWidth={1 / currentView.scale}
                    dash={[6 / currentView.scale, 4 / currentView.scale]}
                    listening={cropHandles}
                    draggable={cropHandles}
                    onDragMove={onCropDragMove}
                    onDragEnd={commitCropEdit}
                    onTransform={onCropTransform}
                    onTransformEnd={commitCropEdit}
                    onMouseEnter={() => cropCursor("move")}
                    onMouseLeave={() => cropCursor("")}
                  />
                  </>
                )}
                {stripShown && (
                  <KonvaRect
                    name="cut-strip"
                    {...stripShown}
                    fill="black"
                    opacity={0.45}
                    stroke="#ffffff"
                    strokeWidth={1 / currentView.scale}
                    dash={[6 / currentView.scale, 4 / currentView.scale]}
                    listening={false}
                  />
                )}
                {(outlined.length > 0 || marqueeArea) && (
                  <Group name="picked-outlines" {...groupAttrs} listening={false}>
                    <Group ref={outlinesRef}>
                      {outlined.map((shape) => (
                        <KonvaRect key={shape.id} name="picked-outline" {...outlineBox(shape, rotation, OUTLINE_GAP / currentView.scale)} stroke={HANDLE_COLOR} strokeWidth={1.5 / currentView.scale} />
                      ))}
                    </Group>
                    {marqueeArea && (
                      <KonvaRect name="marquee" {...marqueeArea} fill="rgba(0, 161, 255, 0.12)" stroke={HANDLE_COLOR} strokeWidth={1 / currentView.scale} />
                    )}
                  </Group>
                )}
                <Transformer
                  ref={transformerRef}
                  rotateEnabled={selected?.type === "stamp"}
                  rotationSnaps={selected?.type === "stamp" && shiftHeld ? ROTATION_SNAPS : NO_SNAPS}
                  rotationSnapTolerance={7.5}
                  shiftBehavior={selected?.type === "stamp" ? "none" : selected?.type === "image" ? "inverted" : "default"}
                  ignoreStroke
                  padding={handlePadding}
                  shouldOverdrawWholeArea={outOfSight}
                  flipEnabled={turnsOver(selected?.type)}
                  keepRatio={pointerSelected || keepsRatio(selected)}
                  enabledAnchors={pointerSelected ? CORNER_ANCHORS : anchorsFor(selected)}
                />
                {handleBase && (
                  <Group name="oriented-handles" {...groupAttrs}>
                    <LineHandles
                      shape={bending?.id === handleBase.id ? bending : handleBase}
                      base={handleBase}
                      scale={currentView.scale}
                      onPreview={setBending}
                      onCommit={commitLine}
                    />
                  </Group>
                )}
                {spotLens && (
                  <Group name="oriented-handles" {...groupAttrs}>
                    <Circle name={`${LINE_HANDLE} ${LINE_HANDLE}-spot`}
                      x={spotLens.spot[0]} y={spotLens.spot[1]}
                      radius={LINE_HANDLE_RADIUS / currentView.scale}
                      fill="#ffffff" stroke={HANDLE_COLOR} strokeWidth={1.5 / currentView.scale} draggable
                      onDragMove={(event: Konva.KonvaEventObject<DragEvent>) => {
                        const at = event.target.position();
                        setSpotting({ ...spotLens, spot: [at.x, at.y] });
                      }}
                      onDragEnd={(event: Konva.KonvaEventObject<DragEvent>) => {
                        event.cancelBubble = true;
                        const at = event.target.position();
                        setSpotting(null);
                        if (selected?.type === "magnify" && (at.x !== selected.spot[0] || at.y !== selected.spot[1])) {
                          commit(replaceShape(doc, { ...spotLens, spot: [at.x, at.y] }));
                        }
                      }}
                    />
                  </Group>
                )}
                {tailShown && tailBase && (
                  <Group name="oriented-handles" {...groupAttrs}>
                    <Circle name={`${LINE_HANDLE} ${LINE_HANDLE}-tail`}
                      x={tailShown.tail.x} y={tailShown.tail.y}
                      radius={LINE_HANDLE_RADIUS / currentView.scale}
                      fill="#ffffff" stroke={HANDLE_COLOR} strokeWidth={1.5 / currentView.scale} draggable
                      onDragMove={(event: Konva.KonvaEventObject<DragEvent>) => {
                        const at = event.target.position();
                        setTailing({ ...tailBase, tail: { x: at.x, y: at.y } });
                      }}
                      onDragEnd={(event: Konva.KonvaEventObject<DragEvent>) => {
                        event.cancelBubble = true;
                        const at = event.target.position();
                        setTailing(null);
                        if (selected?.type === "callout" && (at.x !== selected.tail.x || at.y !== selected.tail.y)) {
                          commit(replaceShape(doc, { ...selected, tail: { x: at.x, y: at.y } }));
                        }
                      }}
                    />
                  </Group>
                )}
                {cropHandles && (
                  <Transformer
                    ref={cropTransformerRef}
                    name="crop-handles"
                    rotateEnabled={false}
                    flipEnabled={false}
                    ignoreStroke
                    keepRatio={cropRatio !== null}
                    enabledAnchors={cropRatio !== null ? CORNER_ANCHORS : ALL_ANCHORS}
                  />
                )}
              </Layer>
            </Stage>
          )}
          {eyedropper && dropperAt && image && (
            <Loupe image={image} pointer={dropperAt.pointer} pixel={dropperAt.pixel} scale={1} viewport={size} />
          )}
          {wheelAt && <ToolWheel at={wheelAt} active={tool} onPick={pickTool} onClose={closeWheel} />}
          {textDraft && draftLook && (
            <TextDraftBox
              {...draftLook}
              value={textDraft.value}
              at={{ x: currentView.x + textDraft.at.x * currentView.scale, y: currentView.y + textDraft.at.y * currentView.scale }}
              scale={currentView.scale}
              onChange={(value) => setTextDraft({ ...textDraft, value })}
              onCommit={commitText}
              onCancel={() => {
                committedDraft.current = textDraft;
                setTextDraft(null);
              }}
            />
          )}
        </div>
      </div>
      <footer className="editor-status">
        <div className="status-captures" role="group" aria-label="Captures">
          <button
            type="button"
            className="icon-button"
            aria-label="Previous capture"
            title={`Previous capture (${pickedIds.length > 0 ? STEP_MODIFIER : ""}←)`}
            disabled={!info?.hasNewer}
            onClick={() => void stepCapture("newer")}
          >
            <ChevronLeftIcon />
          </button>
          <button
            type="button"
            className="icon-button"
            aria-label="Next capture"
            title={`Next capture (${pickedIds.length > 0 ? STEP_MODIFIER : ""}→)`}
            disabled={!info?.hasOlder}
            onClick={() => void stepCapture("older")}
          >
            <ChevronRightIcon />
          </button>
        </div>
        <span className="status-file" title={info?.fileName}>{info?.fileName ?? "Loading…"}</span>
        {canvas && (
          <span title={grown && imageSize ? `Capture ${imageSize.width}×${imageSize.height}` : undefined}>
            {canvas.width}×{canvas.height}
          </span>
        )}
        {shownCrop && <span>
          Crop {Math.round(shownCrop.width)}×{Math.round(shownCrop.height)}
        </span>}
        {output && (framed || outputScale !== 1 || oriented) && (
          <span>
            Output {output.width}×{output.height}
          </span>
        )}
        <span className="status-message" role="status" title={notice?.detail}>
          {annotations.closeHeld ? "Could not save your edits. Close again to discard them." : message ?? (draftLook && draftLook.kind !== "keycap" ? TYPING_HINT : edgeHint ? "Past the edge is left out" : statusText(annotations.status))}
        </span>
        {edgeHint && !annotations.closeHeld && (
          <button type="button" className="status-action" title="Make room for what lies past the edge" onClick={() => commit(withFitCanvas(doc, true))}>
            <FitCanvasIcon />
            Fit canvas
          </button>
        )}
        <div className="status-zoom" role="group" aria-label="Zoom controls">
          <button type="button" className="icon-button" onClick={() => zoomBy(1 / ZOOM_STEP)} aria-label="Zoom out" title={`Zoom out (${keys("Mod+-")})`}>
            <ZoomOutIcon />
          </button>
          <span className="zoom" aria-label="Zoom">
            {Math.round(currentView.scale * captureScale * 100)}%
          </span>
          <button type="button" className="icon-button" onClick={() => zoomBy(ZOOM_STEP)} aria-label="Zoom in" title={`Zoom in (${keys("Mod")}${IS_MAC ? "" : "+"}+)`}>
            <ZoomInIcon />
          </button>
          <button type="button" className="icon-button" onClick={() => setView(null)} aria-label="Fit" title={`Fit to window (${keys("Mod+0")})`}>
            <FitIcon />
          </button>
        </div>
      </footer>
    </main>
  );
}

function statusText(status: ReturnType<typeof useAnnotations>["status"]): string {
  switch (status) {
    case "saving":
      return "Saving…";
    case "saved":
      return "Annotations saved";
    case "error":
      return "Could not save annotations";
    default:
      return "";
  }
}
