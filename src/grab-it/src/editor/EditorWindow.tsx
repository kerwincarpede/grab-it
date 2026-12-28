import { Fragment, useCallback, useEffect, useMemo, useRef, useState, type MouseEvent as ReactMouseEvent, type RefObject } from "react";
import type Konva from "konva";
import { Circle, Group, Image as KonvaImage, Layer, Line, Rect as KonvaRect, Stage, Transformer } from "react-konva";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { isComposing } from "../app/composing";
import { chooseExportFile } from "../app/exportDialog";
import "./editor.css";
import { getEditorPreferences, MAX_BACKDROP_PRESETS, MAX_FAVORITE_COLORS, setBackdropPresets, setFavoriteColors } from "../settings/api";
import { isMacPlatform } from "../settings/accelerator";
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
import BackdropPanel from "./BackdropPanel";
import AiAnnotatePanel from "./AiAnnotatePanel";
import { applySuggestions, pendingSuggestions, requestAnnotations, suggestedMessage, suggestionShapes, type PendingSuggestion } from "./aiAnnotate";
import { SparkleIcon } from "../library/icons";
import { openMain } from "../app/api";
import { defaultTailOffset } from "./callout";
import { copyShotText, hasShotText, textCopied, watchShotText, type OcrLine, type ShotText } from "../library/api";
import { capturePixel, pixelColor } from "./eyedropper";
import { blursFor, findDetails, findWord, wordAt } from "./redact";
import { imageEdges, NO_EDGES, orientEdges, type Edges } from "./edges";
import { bandReach, fitToBand, imageTextBand } from "./textBand";
import {
  cutAnnotations,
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
  EyedropperIcon,
  FillIcon,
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
  SendBackwardIcon,
  ZoomInIcon,
  ZoomOutIcon,
} from "./icons";
import {
  BACKDROP_FILLS,
  COLORS,
  CROP_ASPECTS,
  sameBackdrop,
  TOOLS,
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
  canvasBounds,
  cropInside,
  isGrown,
} from "./model";
import {
  displaySize,
  flip,
  groupTransform,
  isIdentity,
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
import ShapeNode, { SpotlightDim } from "./ShapeNode";
import StampPicker from "./StampPicker";
import { DEFAULT_STAMP, KEYCAP, MAX_KEYCAP_LABEL, pickId, stampBox, takesColor } from "./stamps";
import ToolWheel from "./ToolWheel";
import {
  addShape,
  ALL_ANCHORS,
  ALL_SIDES,
  anchorSides,
  anchorsFor,
  beginShape,
  bendLine,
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
  duplicateShape,
  imageAt,
  imageBeside,
  keepsRatio,
  reorderShape,
  finishShape,
  fitCropToRatio,
  hasLineHandles,
  highlighterPreset,
  holdCropSides,
  MIN_SIZE,
  modifierTool,
  moveCrop,
  moveLineEnd,
  moveShape,
  nearestLine,
  needsLabel,
  newId,
  nudgeDelta,
  pickedStamp,
  placeStamp,
  releaseRestores,
  replaceShape,
  resizeCrop,
  restyleShape,
  snapAngle,
  snapCropDrag,
  snapCropEdges,
  spotlightDim,
  stepNumbers,
  stepStrokeWidth,
  straightenPath,
  STRAIGHTEN_SNAP,
  textLook,
  textLookFields,
  textLookStyle,
  transformShape,
  withCaptureBorders,
  type NodeTransform,
  type Placing,
} from "./tools";
import { useAnnotations } from "./useAnnotations";
import { useEditorPreferences } from "./useEditorPreferences";
import { useBackdropImage } from "./useBackdropImage";
import { loadAssetImage, useAssetImages } from "./useAssetImages";
import { useStampImages } from "./useStampImage";
import WidthControl from "./WidthControl";
import ArrowStylePicker from "./ArrowStylePicker";
import { arrowStyle, bendElbow, elbowMidpoint, isElbow, type ArrowStyle } from "./arrowStyles";

const MIN_ZOOM = 0.05;
const MAX_ZOOM = 16;
const ZOOM_STEP = 1.2;
const clampZoom = (scale: number, captureScale: number) =>
  Math.min(MAX_ZOOM / captureScale, Math.max(MIN_ZOOM / captureScale, scale));
const MESSAGE_MS = 4000;
const BLUR_MODES: { mode: BlurMode; label: string }[] = [
  { mode: "pixelate", label: "Pixelate" },
  { mode: "blur", label: "Smooth" },
];
const TEXT_LOOKS: { look: TextLook; label: string; title: string }[] = [
  { look: "plain", label: "Plain", title: "Plain text" },
  { look: "pill", label: "Pill", title: "Text on a coloured pill" },
  { look: "outline", label: "Outline", title: "Text with a contrasting outline" },
  { look: "shadow", label: "Shadow", title: "Text with a soft drop shadow" },
];
const WIDTH_SCROLL_STEP = 40;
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

const ROTATION_SNAPS = Array.from({ length: 24 }, (_, i) => i * 15);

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

function PaintNode({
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
}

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

function fitView(bounds: Rect, size: { width: number; height: number }, captureScale: number): View {
  const scale = clampZoom(
    Math.min(1 / captureScale, (size.width - 32) / bounds.width, (size.height - 32) / bounds.height),
    captureScale,
  );
  return {
    scale,
    x: Math.round((size.width - bounds.width * scale) / 2 - bounds.x * scale),
    y: Math.round((size.height - bounds.height * scale) / 2 - bounds.y * scale),
  };
}

const CONTROL_INPUTS = new Set(["range", "color", "checkbox", "radio", "button"]);
const isControl = (target: EventTarget | null) => target instanceof HTMLInputElement && CONTROL_INPUTS.has(target.type);
const isTyping = (target: EventTarget | null) =>
  target instanceof HTMLElement &&
  ((target.tagName === "INPUT" && !isControl(target)) || target.tagName === "TEXTAREA" || target.isContentEditable);

const IS_MAC = isMacPlatform();
const STEP_MODIFIER = IS_MAC ? "⌥ " : "Alt+";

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
  const annotations = useAnnotations();
  const { doc: storedDoc, commit: commitDoc, preview: previewDoc, settle, adopt, info, undo: undoDoc, redo: redoDoc, freeze, thaw } = annotations;
  const { image: capture, error: imageError } = useCaptureImage(info !== null);
  const doc = useMemo(() => {
    if (!capture) return storedDoc;
    const cuts = validCuts(capture, storedDoc.cuts);
    const crop = storedDoc.crop ? cropInside(storedDoc.crop, canvasBounds(joinedSize(capture, cuts), storedDoc.shapes)) : storedDoc.crop;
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
  const resizeRef = useRef<HTMLDivElement>(null);
  const lookRef = useRef<HTMLDivElement>(null);

  const [view, setView] = useState<View | null>(null);
  const [tool, setTool] = useState<Tool>(DEFAULT_CHOICES.tool);
  const [style, setStyle] = useState<Omit<Style, "strokeWidth">>(DEFAULT_CHOICES.style);
  const [highlighterColor, setHighlighterColor] = useState<string | undefined>(DEFAULT_CHOICES.highlighterColor);
  const [nextArrowStyle, setNextArrowStyle] = useState<ArrowStyle>("classic");
  const [widths, setWidths] = useState<Widths>(DEFAULT_CHOICES.widths);
  const [pickedId, setSelectedId] = useState<string | null>(null);
  const selectedId = pickedId === POINTER_ID || doc.shapes.some((shape) => shape.id === pickedId) ? pickedId : null;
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
  const [message, setMessage] = useState<string | null>(null);
  const [privateFor, setPrivateFor] = useState<{ path: string | null; ids: string[] } | null>(null);
  const [findingPrivate, setFindingPrivate] = useState(false);
  const [aiOpen, setAiOpen] = useState(false);
  const [aiPrompt, setAiPrompt] = useState("");
  const [aiBusy, setAiBusy] = useState(false);
  const [aiNeedsProvider, setAiNeedsProvider] = useState(false);
  const [aiMessage, setAiMessage] = useState<string | null>(null);
  const [aiSuggestions, setAiSuggestions] = useState<{ path: string | null; pending: PendingSuggestion[] } | null>(null);
  const aiRequest = useRef(0);
  const aiRef = useRef<HTMLDivElement>(null);
  const [storedFor, setStoredFor] = useState<{ path: string; id: number; text: ShotText } | null>(null);
  const [backdropOpen, setBackdropOpen] = useState(false);
  const [resizeOpen, setResizeOpen] = useState(false);
  const [lookOpen, setLookOpen] = useState(false);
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
  const preview = useCallback(
    (next: Annotations) => {
      if (next !== docRef.current) previewDoc(next);
    },
    [previewDoc],
  );

  const drawStyle = (drawWith: Tool): Style => ({
    ...style,
    color: drawWith === "highlighter" ? (highlighterColor ?? style.color) : style.color,
    strokeWidth: widthFor(widths, drawWith),
    arrowStyle: nextArrowStyle,
    fontSize: widthFor(widths, "text"),
    stepRadius: widthFor(widths, "step"),
    stampSize: widthFor(widths, "stamp"),
  });

  const imageSize = useMemo(() => (image ? { width: image.width, height: image.height } : null), [image]);
  const canvas = useMemo(() => (imageSize ? canvasBounds(imageSize, doc.shapes) : null), [imageSize, doc.shapes]);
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
  const captureScale = info?.scaleFactor && info.scaleFactor > 0 ? info.scaleFactor : fallbackScale();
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
    if (!backdrop || tool === "crop" || tool === "cut") return { area: whole, bounds: whole, layout: null };
    const area = doc.crop ? orientRect(doc.crop, imageSize, o) : whole;
    const layout = backdropLayout(area, backdrop, captureScale, borders);
    return { area, bounds: { x: area.x - layout.x, y: area.y - layout.y, width: layout.width, height: layout.height }, layout };
  }, [imageSize, canvas, backdrop, tool, doc.crop, captureScale, rotation, flipX, flipY, borders]);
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
    if (!seeThrough || !image || !imageSize || !frame?.layout?.shadow) return null;
    try {
      return orientedCanvas(image, doc.crop ?? { x: 0, y: 0, ...imageSize }, imageSize, { rotation, flipX, flipY });
    } catch {
      return null;
    }
  }, [seeThrough, image, imageSize, frame, doc.crop, rotation, flipX, flipY]);
  const clearParts = Boolean(frame?.layout?.shadow && imageSize && reachesPast(frame.area, imageSize, { rotation, flipX, flipY }));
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

  useEffect(() => {
    const transformer = transformerRef.current;
    if (!transformer) return;
    const node = selectedId && editable && !lineSelected ? contentRef.current?.findOne(`#${selectedId}`) : null;
    transformer.nodes(node ? [node] : []);
    transformer.getLayer()?.batchDraw();
  }, [selectedId, editable, lineSelected, doc, pointerImage]);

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
    if (!message) return;
    const timer = window.setTimeout(() => setMessage(null), MESSAGE_MS);
    return () => window.clearTimeout(timer);
  }, [message]);

  useEffect(() => {
    if (!resizeOpen) return;
    const onPointerDown = (event: PointerEvent) => {
      if (!(event.target instanceof Node) || resizeRef.current?.contains(event.target)) return;
      if (resizeRef.current?.contains(document.activeElement)) settleFocus();
      setResizeOpen(false);
    };
    document.addEventListener("pointerdown", onPointerDown);
    return () => document.removeEventListener("pointerdown", onPointerDown);
  }, [resizeOpen]);

  useEffect(() => {
    if (!lookOpen) return;
    const onPointerDown = (event: PointerEvent) => {
      if (event.target instanceof Node && !lookRef.current?.contains(event.target)) setLookOpen(false);
    };
    document.addEventListener("pointerdown", onPointerDown);
    return () => document.removeEventListener("pointerdown", onPointerDown);
  }, [lookOpen]);

  useEffect(() => {
    if (!aiOpen) return;
    const onPointerDown = (event: PointerEvent) => {
      if (event.target instanceof Node && !aiRef.current?.contains(event.target) && !container.current?.contains(event.target)) setAiOpen(false);
    };
    document.addEventListener("pointerdown", onPointerDown);
    return () => document.removeEventListener("pointerdown", onPointerDown);
  }, [aiOpen]);

  useEffect(() => {
    if (!backdropOpen) return;
    const onPointerDown = (event: PointerEvent) => {
      if (event.target instanceof Node && !backdropRef.current?.contains(event.target)) setBackdropOpen(false);
    };
    document.addEventListener("pointerdown", onPointerDown);
    return () => document.removeEventListener("pointerdown", onPointerDown);
  }, [backdropOpen]);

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
        const keycap = placeStamp({ name: KEYCAP.name, label }, textDraft.keycap, { color: style.color, stampSize: widthFor(widths, "stamp") });
        commit(addShape(doc, keycap));
        setSelectedId(keycap.id);
      }
      setTextDraft(null);
      return;
    }
    const corner = (fontSize: number) =>
      imageSize ? textCorner(textDraft.at, value, fontSize, imageSize, orientation) : textDraft.at;
    if (existing && (existing.type === "text" || existing.type === "callout")) {
      if (value === existing.text) {
        setTextDraft(null);
        return;
      }
      const edited = isIdentity(orientation) ? { ...existing, text: value } : { ...existing, text: value, ...corner(existing.fontSize) };
      commit(value ? replaceShape(doc, edited) : deleteShape(doc, existing.id));
    } else if (value && textDraft.tail) {
      const fontSize = widthFor(widths, "callout");
      const at = corner(fontSize);
      const callout: CalloutShape = {
        id: newId(),
        type: "callout",
        color: style.color,
        x: at.x,
        y: at.y,
        text: value,
        fontSize,
        ...(style.background ? { background: true } : {}),
        tail: textDraft.tail,
      };
      commit(addShape(doc, callout));
      setSelectedId(callout.id);
    } else if (value) {
      const at = corner(widthFor(widths, "text"));
      const text: TextShape = {
        id: newId(),
        type: "text",
        color: style.color,
        x: at.x,
        y: at.y,
        text: value,
        fontSize: widthFor(widths, "text"),
        ...textLookFields(textLook(style)),
      };
      commit(addShape(doc, text));
      setSelectedId(text.id);
    }
    setTextDraft(null);
  }, [textDraft, doc, commit, style, widths, imageSize, orientation]);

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
    if (override) {
      if (hit.annotation) suppressDrag(hit.annotation);
      else if (hit.crop) suppressDrag(hit.crop);
      else if (panning) suppressDrag(event.target.getStage() ?? event.target);
    } else if (hit.annotation || hit.crop) {
      return;
    }
    if (drawWith === "select") {
      setSelectedId(null);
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
    if (!draft && !cropDrag && !calloutDrag && !cutDrag) return;
    const at = pointer();
    if (!at) return;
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

  const onMouseUp = () => {
    if (suppressedDrag.current) {
      suppressedDrag.current.node.draggable(suppressedDrag.current.draggable);
      suppressedDrag.current = null;
    }
    if (textAt.current) {
      setTextDraft({ at: textAt.current, value: "" });
      textAt.current = null;
    }
    if (calloutDrag) {
      const end = shownPointer() ?? calloutDrag.end;
      const clicked = Math.hypot(end.x - calloutDrag.start.x, end.y - calloutDrag.start.y) * currentView.scale < CALLOUT_CLICK_PX;
      const offset = defaultTailOffset(widthFor(widths, "callout"));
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
      const finished = finishShape(draft);
      let shape = finished;
      if (finished?.type === "highlighter") {
        const band = image ? imageTextBand(image, finished.points, bandReach(finished.strokeWidth)) : null;
        shape = band
          ? fitToBand(finished, band, widthFor(widths, "highlighter"))
          : { ...finished, points: straightenPath(finished.points, finished.strokeWidth) };
      }
      if (shape) {
        commit(addShape(doc, shape));
        setSelectedId(shape.id);
      } else if (draft.type === "blur") {
        void blurWord({ x: draft.x, y: draft.y });
      }
      setDraft(null);
    }
    if (cropDrag && shownCanvas) {
      const shown = cropDragBox(cropDrag, shownCanvas);
      if (shown.width >= MIN_SIZE && shown.height >= MIN_SIZE) commit({ ...doc, crop: shownToCapture(shown) });
      setCropDrag(null);
    }
    if (cutDrag && shownSize && imageSize) {
      const cut = cutFromStrip(cutStripBox(cutDrag, shownSize), imageSize, orientation, cutEdge);
      if (cut) commit(cutAnnotations(doc, cut));
      setCutDrag(null);
    }
  };

  const restoreCuts = () => {
    if (!doc.cuts?.length) return;
    commit(restoreStrips(doc));
    setSelectedId(null);
  };

  const zoomBy = (factor: number) => {
    const scale = clampZoom(currentView.scale * factor, captureScale);
    const centre = { x: size.width / 2, y: size.height / 2 };
    const anchor = { x: (centre.x - currentView.x) / currentView.scale, y: (centre.y - currentView.y) / currentView.scale };
    setView({ scale, x: centre.x - anchor.x * scale, y: centre.y - anchor.y * scale });
  };

  const pickTool = useCallback((next: Tool) => {
    setTool(next);
    setWheelAt(null);
    setEyedropper(false);
    setDropperAt(null);
    if (next !== "select") setSelectedId(null);
  }, []);

  const restoreTool = useCallback((previous: Tool) => {
    setTool(previous);
    if (previous === "crop" || previous === "cut" || previous === "pan") setSelectedId(null);
  }, []);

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

  const changeShape = (id: string, transform: NodeTransform) => {
    setMoving(null);
    const shape = doc.shapes.find((candidate) => candidate.id === id);
    if (shape) commit(replaceShape(doc, transformShape(shape, transform)));
  };

  const moveShapeLive = (id: string, transform: NodeTransform) => {
    if (id === selectedId && (lineSelected || selected?.type === "magnify" || selected?.type === "callout")) setMoving({ id, transform });
  };

  const commitLine = (shape: LineShape) => {
    setBending(null);
    const old = doc.shapes.find((candidate) => candidate.id === shape.id);
    if (old && JSON.stringify(old) !== JSON.stringify(shape)) commit(replaceShape(doc, shape));
  };

  const restyleSelected = useCallback(
    (next: Partial<Style>, put = commit) => {
      if (!selected) return;
      const restyled = restyleShape(selected, next);
      if (restyled !== selected) put(replaceShape(doc, restyled));
    },
    [selected, doc, commit],
  );

  const optionsFor = selected?.type ?? tool;
  const editingHighlight = selected?.type === "highlighter" && tool !== "highlighter";
  const barColor =
    selected?.type === "highlighter"
      ? selected.color
      : optionsFor === "highlighter"
        ? (highlighterColor ?? style.color)
        : style.color;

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
    const color = barColor.toLowerCase();
    changeFavorites((colors) => (canSaveFavorite(colors, color) ? [...colors, color] : colors));
  };

  const removeFavorite = (color: string) => changeFavorites((colors) => colors.filter((candidate) => candidate !== color));

  const pickStampId = (id: string) => {
    setStyle((now) => ({ ...now, stamp: id }));
    if (selected?.type === "stamp") restyleSelected(selected.color ? { stamp: id } : { stamp: id, color: style.color });
  };

  const shownStamp = selected?.type === "stamp" ? pickId({ name: selected.name, label: selected.label }) : (style.stamp ?? DEFAULT_STAMP);
  const colourless = optionsFor === "crop" || optionsFor === "cut" || (optionsFor === "stamp" && !takesColor(pickedStamp({ stamp: shownStamp }).name));
  const width = widthKind(optionsFor);
  const shownWidth = Math.round(
    selected?.type === "text" || selected?.type === "callout"
      ? selected.fontSize
      : selected?.type === "step"
        ? selected.radius
        : selected?.type === "stamp"
          ? selected.size
          : selected?.type === "highlighter"
            ? highlighterPreset(selected)
            : selected && "strokeWidth" in selected
              ? selected.strokeWidth
              : widthFor(widths, optionsFor),
  );

  const changeWidth = useCallback(
    (next: number) => {
      if (!width) return;
      if (!editingHighlight) setWidths((now) => ({ ...now, [optionsFor]: next }));
      restyleSelected(
        width.preview === "text"
          ? { fontSize: next }
          : width.preview === "step"
            ? { stepRadius: next }
            : width.preview === "stamp"
              ? { stampSize: next }
              : { strokeWidth: next },
      );
    },
    [width, editingHighlight, optionsFor, restyleSelected],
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
    const stage = stageRef.current;
    const screen = stage?.getPointerPosition();
    if (!screen) return;
    const scale = clampZoom(event.evt.deltaY < 0 ? currentView.scale * ZOOM_STEP : currentView.scale / ZOOM_STEP, captureScale);
    const anchor = { x: (screen.x - currentView.x) / currentView.scale, y: (screen.y - currentView.y) / currentView.scale };
    setView({ scale, x: screen.x - anchor.x * scale, y: screen.y - anchor.y * scale });
  };

  const removeSelected = useCallback(() => {
    if (!selectedId) return;
    if (selectedId === POINTER_ID) {
      if (capturePointer) commit(showPointer(doc, capturePointer, false));
    } else {
      commit(deleteShape(doc, selectedId));
    }
    setSelectedId(null);
  }, [selectedId, doc, commit, capturePointer]);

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
    if (!sprite || !capturePointer) return;
    commit(withPointer(doc, capturePointer, transformPointer(sprite, capturePointer, transform)));
  };

  const duplicateSelected = useCallback(() => {
    if (!selected) return;
    const copy = duplicateShape(selected, newId(), toCaptureDelta({ x: DUPLICATE_OFFSET, y: DUPLICATE_OFFSET }, orientation));
    commit(addShape(doc, copy));
    setSelectedId(copy.id);
  }, [selected, doc, commit, orientation]);

  const reorderSelected = useCallback(
    (direction: 1 | -1) => {
      if (!selectedId) return;
      const next = reorderShape(doc, selectedId, direction);
      if (next !== doc) commit(next);
    },
    [selectedId, doc, commit],
  );
  const selectedIndex = selectedId ? doc.shapes.findIndex((shape) => shape.id === selectedId) : -1;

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
    [commit, seedAssetImage],
  );

  const pasteImage = useCallback(async () => {
    try {
      const src = await addClipboardImage();
      await addImage(src, (size, on) => imageBeside(src, size, canvasRef.current ?? { x: 0, y: 0, ...on.capture }, on));
    } catch (err) {
      setMessage(`Could not paste: ${errorText(err)}`);
    }
  }, [addImage]);

  const nudgeSelected = useCallback(
    (by: Point) => {
      const move = toCaptureDelta(by, orientation);
      if (selected) commit(replaceShape(doc, moveShape(selected, move.x, move.y)));
      else if (selectedId === POINTER_ID && capturePointer) commit(withPointer(doc, capturePointer, movePointer(capturePointer, move.x, move.y)));
    },
    [selected, selectedId, capturePointer, doc, commit, orientation],
  );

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
      await Promise.all([assetsReady(), stampsReady()]);
      const layer = contentRef.current;
      if (!layer || !imageSize || !canvas) throw new Error("The capture has not loaded yet.");
      const o = { rotation, flipX, flipY };
      const shown = shownCapture && shownCapture !== image ? shownCapture : null;
      const area = shown
        ? blurArea(orientRect(doc.crop ?? canvas, imageSize, o), displaySize(imageSize, o))
        : blurArea(doc.crop ?? canvas, imageSize);
      return flatten(layer, { crop: doc.crop, backdrop, rotation, flipX, flipY, scale: outputScale }, imageSize, currentView, format, {
        scale: captureScale,
        capture: shown ? { image: shown, area } : image ? { image, area } : null,
        image: backdropImageEl,
        borders,
        seeThrough,
        canvas,
      });
    },
    [assetsReady, stampsReady, doc.crop, backdrop, imageSize, canvas, currentView, captureScale, image, shownCapture, backdropImageEl, rotation, flipX, flipY, outputScale, borders, seeThrough],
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
  }, [render]);

  const stepping = useRef(false);
  const stepCapture = useCallback(
    async (direction: Neighbour) => {
      if (stepping.current) return;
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
    [freeze, thaw, info, onMoved],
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
      return;
    }
    setFindingPrivate(true);
    try {
      const [lines, faces] = await Promise.all([captureWords(), editorFaces()]);
      const rects = rectsThroughCuts([...findDetails(lines).flatMap((detail) => detail.rects), ...faces], docRef.current.cuts);
      const ids = addBlurs(rects);
      if (ids.length === 0) setMessage("No private details found");
      else setPrivateFor({ path: capturePath, ids: [...privateIds, ...ids] });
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

  const exportAs = async () => {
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
      setMessage(`Exported to ${target.path}`);
    } catch (err) {
      setMessage(`Export failed: ${errorText(err)}`);
    }
  };

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Shift") setShiftHeld(true);
      const mod = event.ctrlKey || event.metaKey;
      if (mod && event.key === "Enter") {
        event.preventDefault();
        void copyAndClose();
        return;
      }
      const typing = isTyping(event.target);
      if (!event.defaultPrevented && !mod && !event.shiftKey && (event.key === "ArrowLeft" || event.key === "ArrowRight")) {
        const target = event.target;
        const inControl = target instanceof Element && (isControl(target) || target.closest("select, [role='dialog'], [role='menu']"));
        if (event.altKey || (!typing && !selectedId && !inControl)) {
          if (!typing || !IS_MAC) event.preventDefault();
          if (!typing) void stepCapture(event.key === "ArrowLeft" ? "newer" : "older");
          return;
        }
      }
      if (typing || (isControl(event.target) && !mod && !event.altKey && (nudgeDelta(event.key, false) || event.key === " " || event.key === "Enter"))) return;
      const key = event.key.toLowerCase();
      const nudge = mod || event.altKey ? null : nudgeDelta(event.key, event.shiftKey);
      const swatch = mod || event.altKey ? null : colorForKey(event.key);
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
      } else if (mod && key === "d") {
        event.preventDefault();
        duplicateSelected();
      } else if (mod && !event.altKey && !event.shiftKey && key === "v") {
        event.preventDefault();
        void pasteImage();
      } else if (mod && event.altKey && (event.code === "BracketLeft" || event.code === "BracketRight" || event.key === "[" || event.key === "]")) {
        event.preventDefault();
        reorderSelected(event.code === "BracketRight" || event.key === "]" ? 1 : -1);
      } else if (mod && !event.altKey && (event.key === "[" || event.key === "]" || event.code === "BracketLeft" || event.code === "BracketRight")) {
        event.preventDefault();
        if (image) rotateBy(event.key === "[" || event.code === "BracketLeft" ? -1 : 1);
      } else if (nudge) {
        if (!selectedId) return;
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
        setBackdropOpen(false);
        setResizeOpen(false);
        setLookOpen(false);
        setAiOpen(false);
        setWheelAt(null);
      } else if (event.key === " ") {
        event.preventDefault();
        setSpaceHeld(true);
      } else if (!mod && !event.altKey && (event.key === "[" || event.key === "]")) {
        stepWidth(event.key === "[" ? -1 : 1);
      } else if (swatch) {
        changeStyle({ color: swatch });
      } else if (!mod && !event.altKey && key === "i") {
        if (!event.repeat && image) toggleEyedropper();
      } else if (!mod && !event.altKey) {
        const match = TOOLS.find((entry) => entry.key === key);
        if (!match || event.repeat) return;
        hold.current = { key, previous: tool, downAt: Date.now(), used: false };
        pickTool(match.tool);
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
      if (hold.current?.key === event.key.toLowerCase()) endHold();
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
  }, [undoDoc, redoDoc, copy, copyAndClose, stepCapture, removeSelected, duplicateSelected, nudgeSelected, reorderSelected, pasteImage, selectedId, changeStyle, stepWidth, pickTool, restoreTool, tool, image, rotateBy, eyedropper, stopEyedropper, toggleEyedropper]);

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
  }, [addImage]);

  const error = annotations.error ?? imageError;
  const cropShown = (cropDrag && shownCanvas ? cropDragBox(cropDrag, shownCanvas) : null) ?? cropEdit ?? shownCrop;
  const stripShown = cutDrag && shownSize ? cutStripBox(cutDrag, shownSize) : null;
  const crop = cropShown ? shownToCapture(cropShown) : null;
  const placed = doc.shapes.map((shape) => {
    if (bending?.id === shape.id) return bending;
    if (spotting?.id === shape.id) return spotting;
    if (tailing?.id === shape.id) return tailing;
    if (shape.type === "magnify" && moving?.id === shape.id) return transformShape(shape, moving.transform);
    return shape;
  });
  const spotLens = selected?.type === "magnify" && editable ? (spotting?.id === selected.id ? spotting : selected) : null;
  const tailBase =
    selected?.type === "callout" && editable
      ? moving?.id === selected.id
        ? (transformShape(selected, moving.transform) as CalloutShape)
        : selected
      : null;
  const tailShown = tailBase && tailing?.id === tailBase.id ? tailing : tailBase;
  const calloutPreview = (() => {
    const shownCorner = calloutDrag?.end ?? (textDraft?.tail ? textDraft.at : null);
    const tip = calloutDrag?.tip ?? textDraft?.tail;
    if (!shownCorner || !tip) return null;
    const corner = imageSize ? toCapture(shownCorner, imageSize, orientation) : shownCorner;
    return [tip.x, tip.y, corner.x, corner.y];
  })();
  const shapes = draft ? [...placed, draft] : placed;
  const handleBase =
    hasLineHandles(selected) && editable
      ? moving?.id === selected.id
        ? (transformShape(selected, moving.transform) as LineShape)
        : selected
      : null;
  const spotlights = shapes.filter((shape) => shape.type === "spotlight");
  const dim = imageSize ? spotlightDim({ x: 0, y: 0, ...imageSize }, spotlights) : [];
  const framed = frame?.layout ? { area: frame.area, bounds: frame.bounds, layout: frame.layout } : null;
  const output = outputBase ? scaledSize(outputBase, outputScale) : null;
  const paint = framed && backdrop ? backdropPaint(backdrop, framed.layout) : [];

  const boxOptions = optionsFor === "rect" || optionsFor === "ellipse";
  const fillOn = selected?.type === "rect" || selected?.type === "ellipse" ? Boolean(selected.fill) : Boolean(style.fill);
  const shownLook = textLook(selected?.type === "text" ? selected : style);
  const calloutFilled = selected?.type === "callout" ? Boolean(selected.background) : Boolean(style.background);
  const blurMode = (selected?.type === "blur" ? selected.mode : style.blurMode) ?? "pixelate";
  const lensZoom = selected?.type === "magnify" ? selected.zoom : (style.zoom ?? 2);
  const lens = (selected?.type === "magnify" ? selected.lens : style.lens) ?? "round";
  const lensLine = Boolean(selected?.type === "magnify" ? selected.line : style.lensLine);

  useEffect(() => {
    let frameId = 0;
    const draw = () => {
      const layer = contentRef.current;
      if (!clearParts || !frame?.layout || !imageSize || !canvas || !layer) {
        setShadowShape(null);
        return;
      }
      try {
        const area = exportArea(doc.crop, imageSize, currentView, orientation, canvas);
        const content = layer.toCanvas({ ...area, pixelRatio: 1 });
        setShadowShape(shadowPlate(content, content, frame.layout.radius * currentView.scale));
      } catch {
        setShadowShape(null);
      }
    };
    frameId = window.requestAnimationFrame(draw);
    return () => window.cancelAnimationFrame(frameId);
  }, [clearParts, frame, imageSize, canvas, doc, draft, assetImages, image, currentView, orientation]);

  return (
    <main className="editor" data-testid="editor" data-ready={image ? "true" : "false"}>
      <div className="editor-topbar" role="toolbar" aria-label="Style and actions">
        {optionsFor === "stamp" && (
          <StampPicker value={shownStamp} color={(selected?.type === "stamp" ? selected.color : undefined) ?? style.color} onPick={pickStampId} />
        )}
        {!colourless && (
          <div className="bar-group" role="group" aria-label="Colour">
            {COLORS.map((color) => (
              <button
                key={color}
                type="button"
                className="swatch"
                style={{ background: color }}
                aria-label={`Colour ${color}`}
                aria-pressed={barColor.toLowerCase() === color}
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
                aria-pressed={barColor.toLowerCase() === color}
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
              disabled={!favorites || !canSaveFavorite(favorites, barColor)}
              onClick={saveFavorite}
            >
              +
            </button>
            <input
              className="swatch custom"
              aria-label="Custom colour"
              title="Custom colour"
              type="color"
              value={barColor.toLowerCase()}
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
        )}
        {width && (
          <WidthControl
            kind={width}
            value={shownWidth}
            color={(selected && "color" in selected ? selected.color : undefined) ?? barColor}
            onChange={changeWidth}
          />
        )}
        {(optionsFor === "arrow" || tool === "arrow") && (
          <ArrowStylePicker
            value={selected?.type === "arrow" ? arrowStyle(selected.arrowStyle) : nextArrowStyle}
            onPick={(preset) => {
              if (selected?.type === "arrow") restyleSelected({ arrowStyle: preset });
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
          <div className="bar-group segmented" role="group" aria-label="Text style">
            {TEXT_LOOKS.map(({ look, label, title }) => (
              <button key={look} type="button" title={title} aria-pressed={shownLook === look} onClick={() => changeStyle(textLookStyle(look))}>
                {label}
              </button>
            ))}
          </div>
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
          <div className="bar-group segmented" role="group" aria-label="Blur style">
            {BLUR_MODES.map(({ mode, label }) => (
              <button key={mode} type="button" aria-pressed={blurMode === mode} onClick={() => changeStyle({ blurMode: mode })}>
                {label}
              </button>
            ))}
          </div>
        )}
        {optionsFor === "magnify" && (
          <>
            <div className="bar-group segmented" role="group" aria-label="Lens shape">
              {(["round", "square"] as const).map((value) => (
                <button key={value} type="button" aria-pressed={lens === value} onClick={() => changeStyle({ lens: value })}>
                  {value === "round" ? "Round" : "Square"}
                </button>
              ))}
            </div>
            <div className="bar-group segmented" role="group" aria-label="Lens zoom">
              {[2, 3, 4, 5, 6].map((zoom) => (
                <button key={zoom} type="button" aria-pressed={lensZoom === zoom} onClick={() => changeStyle({ zoom })}>{zoom}x</button>
              ))}
            </div>
            <div className="bar-group segmented">
              <button type="button" aria-pressed={lensLine} onClick={() => changeStyle({ lensLine: !lensLine })}>Line to spot</button>
            </div>
          </>
        )}
        {optionsFor === "crop" && (
          <div className="bar-group segmented" role="group" aria-label="Crop ratio">
            {CROP_ASPECTS.map(({ aspect, label }) => (
              <button key={aspect} type="button" aria-pressed={cropAspect === aspect} onClick={() => pickCropAspect(aspect)}>
                {label}
              </button>
            ))}
          </div>
        )}
        {optionsFor === "cut" && (
          <>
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
          </>
        )}
        <div className="bar-group">
          <button type="button" className="icon-button" onClick={undoDoc} disabled={!annotations.canUndo} aria-label="Undo" title="Undo (Ctrl+Z)">
            <UndoIcon />
          </button>
          <button type="button" className="icon-button" onClick={redoDoc} disabled={!annotations.canRedo} aria-label="Redo" title="Redo (Ctrl+Shift+Z)">
            <RedoIcon />
          </button>
          <button type="button" className="icon-button" onClick={removeSelected} disabled={!selectedId} aria-label="Delete" title="Delete (Del)">
            <TrashIcon />
          </button>
        </div>
        <div
          className="bar-group pointer-anchor"
          ref={lookRef}
          onKeyDown={(event) => {
            if (event.key === "Escape") setLookOpen(false);
          }}
        >
          <button
            type="button"
            className="icon-button"
            onClick={() => reorderSelected(1)}
            disabled={selectedIndex < 0 || selectedIndex === doc.shapes.length - 1}
            aria-label="Bring forward"
            title="Bring forward (Ctrl+Alt+])"
          >
            <BringForwardIcon />
          </button>
          <button
            type="button"
            className="icon-button"
            onClick={() => reorderSelected(-1)}
            disabled={selectedIndex <= 0}
            aria-label="Send backward"
            title="Send backward (Ctrl+Alt+[)"
          >
            <SendBackwardIcon />
          </button>
          <button
            type="button"
            className="icon-button"
            onClick={togglePointer}
            disabled={!capturePointer}
            aria-pressed={capturePointer?.shown ?? false}
            aria-label="Pointer"
            title={!capturePointer ? "This capture has no pointer" : capturePointer.shown ? "Hide the pointer" : "Show the pointer"}
          >
            <PointerIcon />
          </button>
          <button
            type="button"
            className="icon-button look-button"
            aria-haspopup="dialog"
            aria-expanded={lookOpen}
            disabled={!capturePointer}
            aria-label="Pointer look"
            title="Swap the pointer for an arrow, hand or text pointer"
            onClick={() => setLookOpen(!lookOpen)}
          >
            <ChevronDownIcon />
          </button>
          {lookOpen && captured && capturePointer && (
            <div className="backdrop-panel pointer-panel" role="dialog" aria-label="Pointer look">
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
            </div>
          )}
        </div>
        <div className="bar-group" role="group" aria-label="Orientation">
          <button type="button" className="icon-button" onClick={() => rotateBy(-1)} disabled={!image} aria-label="Rotate left" title="Rotate left (Ctrl+[)">
            <RotateLeftIcon />
          </button>
          <button type="button" className="icon-button" onClick={() => rotateBy(1)} disabled={!image} aria-label="Rotate right" title="Rotate right (Ctrl+])">
            <RotateRightIcon />
          </button>
          <button
            type="button"
            className="icon-button"
            onClick={() => reorient(flip(orientation, "x"))}
            disabled={!image}
            aria-label="Flip horizontal"
            title="Flip horizontal"
            aria-pressed={orientation.flipX}
          >
            <FlipHorizontalIcon />
          </button>
          <button
            type="button"
            className="icon-button"
            onClick={() => reorient(flip(orientation, "y"))}
            disabled={!image}
            aria-label="Flip vertical"
            title="Flip vertical"
            aria-pressed={orientation.flipY}
          >
            <FlipVerticalIcon />
          </button>
        </div>
        <div
          className="bar-group resize-anchor"
          ref={resizeRef}
          onKeyDown={(event) => {
            if (event.key === "Escape") setResizeOpen(false);
          }}
        >
          <button
            type="button"
            className="text-button"
            aria-haspopup="dialog"
            aria-expanded={resizeOpen}
            data-on={outputScale !== 1 ? "true" : undefined}
            disabled={!image}
            onClick={() => setResizeOpen(!resizeOpen)}
          >
            <ResizeIcon />
            Resize
          </button>
          {resizeOpen && outputBase && <ResizePanel output={outputBase} scale={outputScale} onCommit={commitScale} />}
        </div>
        <div
          className="bar-group backdrop-anchor"
          ref={backdropRef}
          onKeyDown={(event) => {
            if (event.key === "Escape") setBackdropOpen(false);
          }}
        >
          <button
            type="button"
            className="text-button"
            aria-haspopup="dialog"
            aria-expanded={backdropOpen}
            data-on={backdrop ? "true" : undefined}
            onClick={() => {
              if (!backdropOpen) refreshPresets();
              setBackdropOpen(!backdropOpen);
            }}
          >
            <BackdropIcon />
            Backdrop
          </button>
          {backdropOpen && (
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
          {doc.crop && (
            <button type="button" className="icon-button" onClick={() => commit({ ...doc, crop: null })} aria-label="Reset crop" title="Reset crop">
              <CropResetIcon />
            </button>
          )}
        </div>
        <div className="bar-group end">
          <button type="button" className="text-button" onClick={() => void pin()} disabled={!image} title="Pin on top of other windows">
            <PinIcon />
            Pin
          </button>
          <button type="button" className="text-button" onClick={() => void copy()} disabled={!image} title="Copy (Ctrl+C) · Copy and close (Ctrl+Enter)">
            <CopyIcon />
            Copy
          </button>
          {stored && hasShotText(stored.text) && (
            <button type="button" className="text-button" onClick={() => void copyText()} title="Copy the text in the capture">
              <CopyTextIcon />
              Copy text
            </button>
          )}
          <div
            className="ai-annotate-anchor"
            ref={aiRef}
            onKeyDown={(event) => {
              if (event.key === "Escape") setAiOpen(false);
            }}
          >
            <button
              type="button"
              className="text-button"
              aria-haspopup="dialog"
              aria-expanded={aiOpen}
              data-on={aiPreview && aiPreview.length > 0 ? "true" : undefined}
              disabled={!image}
              onClick={() => setAiOpen(!aiOpen)}
              title="Describe boxes, arrows and labels for your AI provider to suggest"
            >
              <SparkleIcon />
              Annotate with AI
            </button>
            {aiOpen && (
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
          <button
            type="button"
            className="text-button"
            onClick={() => void togglePrivate()}
            disabled={!image || findingPrivate}
            aria-pressed={privateBlurs !== null}
            aria-busy={findingPrivate}
            data-on={privateBlurs !== null ? "true" : undefined}
            title="Blur emails, phone numbers, card numbers, addresses and faces. Found on this computer."
          >
            <ToolIcon tool="blur" />
            Blur private details
          </button>
          <button type="button" className="text-button primary" onClick={() => void exportAs()} disabled={!image}>
            <ExportIcon />
            Export…
          </button>
        </div>
        <div className="bar-group" role="group" aria-label="Captures">
          <button
            type="button"
            className="icon-button"
            aria-label="Previous capture"
            title={`Previous capture (${selectedId ? STEP_MODIFIER : ""}←)`}
            disabled={!info?.hasNewer}
            onClick={() => void stepCapture("newer")}
          >
            <ChevronLeftIcon />
          </button>
          <button
            type="button"
            className="icon-button"
            aria-label="Next capture"
            title={`Next capture (${selectedId ? STEP_MODIFIER : ""}→)`}
            disabled={!info?.hasOlder}
            onClick={() => void stepCapture("older")}
          >
            <ChevronRightIcon />
          </button>
        </div>
      </div>
      <div className="editor-body">
        <div className="editor-rail" role="toolbar" aria-label="Annotation tools" aria-orientation="vertical">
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
                {framed && (
                  <>
                    {paint.map((layer, i) => (
                      <PaintNode key={i} layer={layer} bounds={framed.bounds} blurred={blurredFill} image={backdropImageEl} />
                    ))}
                    {framed.layout.shadow && clearParts && shadowShape && (
                      <Group name="backdrop-shadow" clipX={framed.bounds.x} clipY={framed.bounds.y} clipWidth={framed.bounds.width} clipHeight={framed.bounds.height}>
                        <KonvaImage
                          image={shadowShape}
                          x={framed.area.x - shadowShift(framed.area.width, framed.layout.shadow.blur)}
                          y={framed.area.y}
                          width={framed.area.width}
                          height={framed.area.height}
                          shadowColor="#000000"
                          shadowBlur={framed.layout.shadow.blur}
                          shadowOffsetX={shadowShift(framed.area.width, framed.layout.shadow.blur)}
                          shadowOffsetY={framed.layout.shadow.offsetY}
                          shadowOpacity={framed.layout.shadow.opacity}
                        />
                      </Group>
                    )}
                    {framed.layout.shadow && !clearParts && shadowCaster && (
                      <KonvaImage
                        name="backdrop-shadow"
                        image={shadowCaster}
                        {...framed.area}
                        cornerRadius={framed.layout.radius}
                        shadowColor="#000000"
                        shadowBlur={framed.layout.shadow.blur}
                        shadowOffsetY={framed.layout.shadow.offsetY}
                        shadowOpacity={framed.layout.shadow.opacity}
                      />
                    )}
                    {framed.layout.shadow && !clearParts && !shadowCaster && (
                      <KonvaRect
                        {...framed.area}
                        cornerRadius={framed.layout.radius}
                        fill="#000000"
                        shadowColor="#000000"
                        shadowBlur={framed.layout.shadow.blur}
                        shadowOffsetY={framed.layout.shadow.offsetY}
                        shadowOpacity={framed.layout.shadow.opacity}
                      />
                    )}
                  </>
                )}
              </Layer>
              <Layer
                ref={contentRef}
                clipFunc={framed ? (ctx) => roundedRectPath(ctx, framed.area, framed.layout.radius) : undefined}
              >
                <Group name="oriented" {...groupAttrs}>
                  <KonvaImage name="capture" image={image} listening={tool === "select"} />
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
                      onDragEnd={(event: Konva.KonvaEventObject<DragEvent>) => {
                        event.cancelBubble = true;
                        commitPointerNode(event.target);
                      }}
                      onTransformEnd={(event: Konva.KonvaEventObject<Event>) => commitPointerNode(event.target)}
                    />
                  )}
                  {spotlights.length > 0 && <SpotlightDim dim={dim} />}
                  {shapes.map((shape) => (
                    <Fragment key={shape.id}>
                      <ShapeNode
                        shape={shape}
                        image={image}
                        assets={assetImages}
                        stampImages={stampImages}
                        step={steps.get(shape.id)}
                        dim={dim}
                        editable={editable && shape !== draft}
                        orientation={oriented ? orientation : undefined}
                        onSelect={setSelectedId}
                        onChange={changeShape}
                        onMove={moveShapeLive}
                        onEditText={(id) => {
                          const text = doc.shapes.find((candidate) => candidate.id === id);
                          if ((text?.type === "text" || text?.type === "callout") && imageSize) {
                            setTextDraft({ id, at: shownTextCorner(text, imageSize, orientation), value: text.text });
                          } else if (text?.type === "stamp" && text.name === KEYCAP.name && imageSize) {
                            const centre = toDisplay({ x: text.x, y: text.y }, imageSize, orientation);
                            const box = stampBox(text);
                            setTextDraft({ id, at: { x: centre.x - box.width / 2, y: centre.y - box.height / 2 }, value: text.label ?? "" });
                          }
                        }}
                      />
                    </Fragment>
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
                          onSelect={() => undefined}
                          onChange={() => undefined}
                          onMove={() => undefined}
                          onEditText={() => undefined}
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
              <Layer>
                {crop && cropShown && canvas && !framed && (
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
                <Transformer
                  ref={transformerRef}
                  rotateEnabled={selected?.type === "stamp"}
                  rotationSnaps={selected?.type === "stamp" && shiftHeld ? ROTATION_SNAPS : []}
                  rotationSnapTolerance={7.5}
                  shiftBehavior={selected?.type === "stamp" ? "none" : selected?.type === "image" ? "inverted" : "default"}
                  ignoreStroke
                  flipEnabled={selected?.type !== "magnify" && selected?.type !== "callout" && selected?.type !== "image" && selected?.type !== "stamp" && !pointerSelected}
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
          {textDraft && (
            <input
              className="text-draft"
              aria-label="Text"
              autoFocus
              value={textDraft.value}
              style={{
                left: currentView.x + textDraft.at.x * currentView.scale,
                top: currentView.y + textDraft.at.y * currentView.scale,
                color: style.color,
              }}
              onChange={(event) => setTextDraft({ ...textDraft, value: event.target.value })}
              onBlur={commitText}
              onKeyDown={(event) => {
                if (isComposing(event.nativeEvent)) return;
                if (event.key === "Enter") commitText();
                if (event.key === "Escape") {
                  committedDraft.current = textDraft;
                  setTextDraft(null);
                }
              }}
            />
          )}
        </div>
      </div>
      <footer className="editor-status">
        <span>{info?.fileName ?? "Loading…"}</span>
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
        <span className="status-message" role="status">
          {annotations.closeHeld ? "Could not save your edits. Close again to discard them." : message ?? statusText(annotations.status)}
        </span>
        <div className="status-zoom" role="group" aria-label="Zoom controls">
          <button type="button" className="icon-button" onClick={() => zoomBy(1 / ZOOM_STEP)} aria-label="Zoom out" title="Zoom out">
            <ZoomOutIcon />
          </button>
          <span className="zoom" aria-label="Zoom">
            {Math.round(currentView.scale * captureScale * 100)}%
          </span>
          <button type="button" className="icon-button" onClick={() => zoomBy(ZOOM_STEP)} aria-label="Zoom in" title="Zoom in">
            <ZoomInIcon />
          </button>
          <button type="button" className="icon-button" onClick={() => setView(null)} aria-label="Fit" title="Fit to window">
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
