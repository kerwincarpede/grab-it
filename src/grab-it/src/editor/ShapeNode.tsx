import { memo, useLayoutEffect, useRef, type ReactNode } from "react";
import type Konva from "konva";
import { Circle, Ellipse, Group, Image as KonvaImage, Label, Line, Path, Rect, Shape as KonvaShape, Tag, Text } from "react-konva";
import { COLORS, FILL_OPACITY, SOLID_COVER, type BlurShape, type CalloutShape, type Point, type Rect as Box, type Shape, type StampShape, type TextShape, type TextStyle } from "./model";
import { arrowGeometry } from "./arrowStyles";
import { pixelateFilter, smoothFilter } from "./blurFilters";
import { calloutBubble, calloutOutline, calloutWedge, labelPadding, labelRadius } from "./callout";
import { ADDED_IMAGE, ROUNDED, roundedRectPath, type Clip } from "./flatten";
import type { CaptureImage } from "./cut";
import { coveredBox, roughCells } from "./rough";
import SpotlightDim from "./SpotlightDim";
import { lensPath, magnifyLinePoints, magnifyScene } from "./magnify";
import { displaySize, groupTransform, isIdentity, orientationOf, textSize, uprightTransform, type Orientation } from "./orient";
import { KEYCAP_FONT, stampBox, stampDef, type IconPart } from "./stamps";
import { blurMode, contrastColor, curvePoints, normalizeRect, overlaps, textLook, textShadowColor, wholePixels, withAlpha, type NodeTransform } from "./tools";

interface ShapeNodeProps {
  shape: Shape;
  image: CaptureImage | null;
  step?: number;
  editable: boolean;
  hitBand?: number;
  hidden?: boolean;
  drafting?: boolean;
  onSelect: (id: string, add: boolean) => void;
  onChange: (id: string, transform: NodeTransform) => void;
  onMove?: (id: string, transform: NodeTransform) => void;
  onEditText: (id: string) => void;
  orientation?: Orientation;
  stampImages?: ReadonlyMap<string, HTMLImageElement>;
  assets?: ReadonlyMap<string, HTMLImageElement>;
  dim?: Box[];
  round?: Clip;
}

const NO_DIM: Box[] = [];
const HIT_WIDTH = 12;

const MIRRORED = new Set<Shape["type"]>(["arrow", "line", "freehand", "highlighter", "rect", "ellipse", "blur", "spotlight"]);

function placeOf(node: Konva.Node, type: Shape["type"]): NodeTransform {
  const turn = MIRRORED.has(type) && Math.abs(node.rotation()) > 90 ? -1 : 1;
  return { x: node.x(), y: node.y(), scaleX: node.scaleX() * turn, scaleY: node.scaleY() * turn };
}

function takeTransform(node: Konva.Node, shape: Shape): NodeTransform {
  const transform = placeOf(node, shape.type);
  if (shape.type === "stamp") transform.rotation = node.rotation();
  if (MIRRORED.has(shape.type)) node.rotation(0);
  node.scale({ x: 1, y: 1 });
  if ("points" in shape) node.position({ x: 0, y: 0 });
  return transform;
}

function textLookProps(shape: Pick<TextShape, "color" | "fontSize" | "background" | "textStyle">): Partial<Konva.TextConfig> {
  switch (textLook(shape)) {
    case "outline":
      return {
        stroke: contrastColor(shape.color),
        strokeWidth: Math.max(2, shape.fontSize * 0.12),
        lineJoin: "round",
        fillAfterStrokeEnabled: true,
      };
    case "shadow":
      return {
        shadowColor: textShadowColor(shape.color),
        shadowOpacity: 0.6,
        shadowBlur: shape.fontSize * 0.3,
        shadowOffsetX: 0,
        shadowOffsetY: shape.fontSize * 0.08,
      };
    default:
      return {};
  }
}

function roughBlur(shape: BlurShape, image: CaptureImage, onlyOnceMoved = false) {
  return (ctx: Konva.Context, node: Konva.Shape) => {
    const group = node.getParent();
    const at = group ? placeOf(group, shape.type) : { x: shape.x, y: shape.y, scaleX: 1, scaleY: 1 };
    if (at.scaleX === 0 || at.scaleY === 0) return;
    if (onlyOnceMoved && at.x === shape.x && at.y === shape.y && at.scaleX === 1 && at.scaleY === 1) return;
    const covered = coveredBox(shape, at, image);
    if (!covered) return;
    const { box, x, y, width, height } = covered;
    if (shape.solid) {
      ctx.setAttr("fillStyle", SOLID_COVER);
      ctx.fillRect(x, y, width, height);
      return;
    }
    const smooth = blurMode(shape) === "blur";
    const { cells, source, tone } = roughCells(image, box, shape.pixelSize, smooth);
    ctx.save();
    ctx.setAttr("fillStyle", tone);
    ctx.fillRect(x, y, width, height);
    ctx.setAttr("imageSmoothingEnabled", smooth);
    ctx.drawImage(cells, source.x, source.y, source.width, source.height, x, y, width, height);
    ctx.restore();
  };
}

function BlurCover({ shape, image, box, at }: { shape: BlurShape; image: CaptureImage; box: Box; at: Point }) {
  const ref = useRef<Konva.Image>(null);
  const smooth = blurMode(shape) === "blur";
  useLayoutEffect(() => {
    const node = ref.current;
    if (!node) return;
    node.cache({ pixelRatio: 1 });
    node.getLayer()?.batchDraw();
  }, [image, box.x, box.y, box.width, box.height, shape.pixelSize, smooth]);
  return (
    <KonvaImage
      ref={ref}
      image={image}
      x={at.x}
      y={at.y}
      width={box.width}
      height={box.height}
      crop={box}
      filters={[smooth ? smoothFilter : pixelateFilter]}
      pixelSize={shape.pixelSize}
    />
  );
}

function BlurNode({ shape, image, dim, common, drafting }: { shape: BlurShape; image: CaptureImage | null; dim: Box[]; common: object; drafting: boolean }) {
  if (!image) return null;
  const rect = normalizeRect(shape);
  const box = wholePixels(rect, image);
  const at = box ? { x: box.x - rect.x, y: box.y - rect.y } : { x: 0, y: 0 };
  const pastEdge = !box || box.width < rect.width || box.height < rect.height;
  const cover = () => {
    if (drafting) return <KonvaShape name="blur-draft" listening={false} sceneFunc={roughBlur({ ...shape, ...rect }, image)} />;
    if (!box) return null;
    if (shape.solid) return <Rect name="solid-cover" {...at} width={box.width} height={box.height} fill={SOLID_COVER} />;
    return <BlurCover shape={shape} image={image} box={box} at={at} />;
  };
  return (
    <Group {...common} x={rect.x} y={rect.y}>
      <Rect width={rect.width} height={rect.height} fill="transparent" />
      {pastEdge && !drafting && <KonvaShape name="blur-under" listening={false} sceneFunc={roughBlur({ ...shape, ...rect }, image, true)} />}
      {cover()}
      {box && <SpotlightDim dim={overlaps(dim, box).map((part) => ({ ...part, x: part.x - rect.x, y: part.y - rect.y }))} />}
    </Group>
  );
}

const ICON_EDGE = 1.5;
const ICON_STROKE = 3;

function IconPartNode({ part, color }: { part: IconPart; color: string }) {
  const round = { lineCap: "round" as const, lineJoin: "round" as const };
  switch (part.paint) {
    case "stroke":
      return (
        <>
          <Path data={part.d} stroke="#ffffff" strokeWidth={ICON_STROKE + ICON_EDGE * 2} {...round} />
          <Path data={part.d} stroke={color} strokeWidth={ICON_STROKE} {...round} />
        </>
      );
    case "fill":
      return <Path data={part.d} fill={color} stroke="#ffffff" strokeWidth={ICON_EDGE} {...round} />;
    case "mark":
      return <Path data={part.d} stroke={contrastColor(color)} strokeWidth={2.4} {...round} />;
  }
}

function StampNode({ shape, stampImages, common, upright, onEditText }: {
  shape: StampShape;
  stampImages?: ReadonlyMap<string, HTMLImageElement>;
  common: object;
  upright: ReturnType<typeof uprightTransform> | null;
  onEditText: (id: string) => void;
}) {
  const def = stampDef(shape.name);
  const image = def?.url ? stampImages?.get(def.url) : undefined;
  if (!def) return null;
  const { width, height } = stampBox(shape);
  const color = shape.color ?? COLORS[0];
  const corner = { x: -width / 2, y: -height / 2 };
  let content: ReactNode = null;
  if (def.kind === "icon") {
    content = (
      <Group {...corner} scaleX={width / 24} scaleY={height / 24}>
        {def.parts?.map((part, i) => <IconPartNode key={i} part={part} color={color} />)}
      </Group>
    );
  } else if (def.kind === "keycap") {
    const radius = height * 0.18;
    const face = height * 0.86;
    content = (
      <>
        <Rect {...corner} width={width} height={height} cornerRadius={radius} fill={color} />
        <Rect {...corner} width={width} height={height} cornerRadius={radius} fill="rgba(0, 0, 0, 0.3)" />
        <Rect {...corner} width={width} height={face} cornerRadius={radius} fill={color} stroke="rgba(255, 255, 255, 0.35)" strokeWidth={Math.max(1, height * 0.03)} />
        <Text
          {...corner}
          width={width}
          height={face}
          text={shape.label ?? ""}
          fontSize={height * KEYCAP_FONT}
          fontStyle="bold"
          fill={contrastColor(color)}
          align="center"
          verticalAlign="middle"
          wrap="none"
        />
      </>
    );
  } else if (image) {
    content = <KonvaImage image={image} {...corner} width={width} height={height} />;
  }
  return (
    <Group
      {...common}
      x={shape.x}
      y={shape.y}
      rotation={shape.rotation ?? 0}
      onDblClick={def.kind === "keycap" ? () => onEditText(shape.id) : undefined}
    >
      <Group {...(upright ?? {})}>
        <Rect {...corner} width={width} height={height} fill="transparent" />
        {content}
      </Group>
    </Group>
  );
}

interface LabelText {
  text: string;
  fontSize: number;
  lineHeight?: number;
  color: string;
  background?: boolean;
  textStyle?: TextStyle;
}

function labelNode(label: LabelText, props: object = {}) {
  const { text, fontSize, lineHeight = 1, color, background } = label;
  if (background) {
    const padding = labelPadding(fontSize);
    return (
      <Label {...props} offsetX={padding} offsetY={padding}>
        <Tag fill={color} cornerRadius={labelRadius(fontSize)} />
        <Text text={text} fontSize={fontSize} lineHeight={lineHeight} fontStyle="bold" fill={contrastColor(color)} padding={padding} />
      </Label>
    );
  }
  return <Text {...props} text={text} fontSize={fontSize} lineHeight={lineHeight} fontStyle="bold" fill={color} {...textLookProps(label)} />;
}

function uprightLabel(label: LabelText, upright: ReturnType<typeof uprightTransform> | null) {
  if (!upright) return labelNode(label);
  const box = textSize(label.text, label.fontSize, label.lineHeight);
  return (
    <Group x={box.width / 2} y={box.height / 2} offsetX={box.width / 2} offsetY={box.height / 2} {...upright}>
      {labelNode(label)}
    </Group>
  );
}

function calloutScene(shape: CalloutShape, bubble: Box) {
  return (ctx: Konva.Context, node: Konva.Shape) => {
    const group = node.getParent();
    const sx = group?.scaleX() || 1;
    const sy = group?.scaleY() || 1;
    const origin = group && (sx !== 1 || sy !== 1) ? { x: group.x(), y: group.y() } : shape;
    const tip = { x: (shape.tail.x - origin.x) / sx - bubble.x, y: (shape.tail.y - origin.y) / sy - bubble.y };
    const own = { x: 0, y: 0, width: bubble.width, height: bubble.height };
    ctx.beginPath();
    roundedRectPath(ctx, own, labelRadius(shape.fontSize));
    const wedge = calloutWedge(own, tip, shape.fontSize);
    if (wedge.length > 0) {
      ctx.moveTo(wedge[0], wedge[1]);
      ctx.lineTo(wedge[2], wedge[3]);
      ctx.lineTo(wedge[4], wedge[5]);
      ctx.closePath();
    }
    ctx.strokeShape(node);
    ctx.fillShape(node);
  };
}

function ShapeNode({ shape, image, step, editable, hitBand = HIT_WIDTH, hidden = false, drafting = false, onSelect, onChange, onMove, onEditText, orientation, assets, stampImages, dim = NO_DIM, round }: ShapeNodeProps) {
  const upright = orientation && !isIdentity(orientation) ? uprightTransform(orientation) : null;
  const common = {
    id: shape.id,
    name: "annotation",
    draggable: editable,
    listening: editable,
    visible: !hidden,
    onMouseDown: (event: Konva.KonvaEventObject<MouseEvent>) => onSelect(shape.id, event.evt.shiftKey),
    onTap: () => onSelect(shape.id, false),
    onDragMove: (event: Konva.KonvaEventObject<DragEvent>) => {
      const node = event.target;
      onMove?.(shape.id, { x: node.x(), y: node.y(), scaleX: 1, scaleY: 1 });
    },
    onDragEnd: (event: Konva.KonvaEventObject<DragEvent>) => {
      event.cancelBubble = true;
      onChange(shape.id, takeTransform(event.target, shape));
    },
    onTransformEnd: (event: Konva.KonvaEventObject<Event>) => onChange(shape.id, takeTransform(event.target, shape)),
  };

  switch (shape.type) {
    case "arrow": {
      const { parts, centreline } = arrowGeometry(shape);
      const hitWidth = Math.max(hitBand, shape.strokeWidth);
      return (
        <Group {...common}>
          {editable && centreline && <Path data={centreline} stroke="transparent" strokeWidth={1} hitStrokeWidth={hitWidth} />}
          {parts.map(({ path, strokeWidth }, index) =>
            strokeWidth === undefined ? (
              <Path key={index} data={path} fill={shape.color} />
            ) : (
              <Path key={index} data={path} stroke={shape.color} strokeWidth={strokeWidth} lineCap="round" lineJoin="round" hitStrokeWidth={hitWidth} />
            ),
          )}
        </Group>
      );
    }
    case "line":
      return (
        <Line
          {...common}
          points={curvePoints(shape)}
          bezier={Boolean(shape.control)}
          stroke={shape.color}
          strokeWidth={shape.strokeWidth}
          lineCap="round"
          lineJoin="round"
          hitStrokeWidth={Math.max(hitBand, shape.strokeWidth)}
        />
      );
    case "freehand":
      return (
        <Line
          {...common}
          points={shape.points}
          stroke={shape.color}
          strokeWidth={shape.strokeWidth}
          lineCap="round"
          lineJoin="round"
          tension={0.4}
          hitStrokeWidth={Math.max(hitBand, shape.strokeWidth)}
        />
      );
    case "highlighter":
      return (
        <Line
          {...common}
          points={shape.points}
          stroke={shape.color}
          strokeWidth={shape.strokeWidth}
          opacity={0.4}
          hitStrokeWidth={Math.max(hitBand, shape.strokeWidth)}
          lineCap="round"
          lineJoin="round"
          tension={0.4}
          globalCompositeOperation="multiply"
        />
      );
    case "rect": {
      const rect = normalizeRect(shape);
      return (
        <Rect
          {...common}
          {...rect}
          stroke={shape.color}
          strokeWidth={shape.strokeWidth}
          hitStrokeWidth={Math.max(hitBand, shape.strokeWidth)}
          fill={shape.fill ? withAlpha(shape.color, FILL_OPACITY) : undefined}
          fillEnabled={Boolean(shape.fill)}
        />
      );
    }
    case "ellipse": {
      const rect = normalizeRect(shape);
      return (
        <Ellipse
          {...common}
          x={rect.x}
          y={rect.y}
          radiusX={rect.width / 2}
          radiusY={rect.height / 2}
          offsetX={-rect.width / 2}
          offsetY={-rect.height / 2}
          stroke={shape.color}
          strokeWidth={shape.strokeWidth}
          hitStrokeWidth={Math.max(hitBand, shape.strokeWidth)}
          fill={shape.fill ? withAlpha(shape.color, FILL_OPACITY) : undefined}
          fillEnabled={Boolean(shape.fill)}
        />
      );
    }
    case "magnify": {
      const rect = normalizeRect(shape);
      return (
        <>
          {shape.line && <Line name="magnify-line" points={magnifyLinePoints({ ...shape, ...rect })}
            stroke={shape.color} strokeWidth={shape.strokeWidth} lineCap="round" listening={false} />}
          <KonvaShape {...common} {...rect} fill="#ffffff" stroke={shape.color} strokeWidth={shape.strokeWidth}
            sceneFunc={magnifyScene(shape, image)}
            hitFunc={(ctx, node) => { lensPath(ctx, shape); ctx.fillStrokeShape(node); }} />
        </>
      );
    }
    case "blur":
      return (
        <Group name={ROUNDED} clipFunc={round}>
          <BlurNode shape={shape} image={image} dim={dim} common={common} drafting={drafting} />
        </Group>
      );
    case "image": {
      const element = assets?.get(shape.src);
      const box = normalizeRect(shape);
      const own = orientationOf(shape);
      const named = { ...common, name: `annotation ${ADDED_IMAGE}` };
      const size = displaySize(box, own);
      const drawn = !element ? (
        <Rect {...named} {...box} fill="transparent" />
      ) : isIdentity(own) ? (
        <KonvaImage {...named} image={element} {...box} />
      ) : (
        <Group {...named} x={box.x} y={box.y}>
          <KonvaImage image={element} {...size} {...groupTransform(size, own)} />
        </Group>
      );
      return (
        <Group name={ROUNDED} clipFunc={round}>
          {drawn}
        </Group>
      );
    }
    case "spotlight":
      return <Rect {...common} {...normalizeRect(shape)} fillEnabled={false} stroke="transparent" strokeWidth={1} hitStrokeWidth={hitBand} />;
    case "text":
      if (upright) {
        return (
          <Group {...common} x={shape.x} y={shape.y} onDblClick={() => onEditText(shape.id)}>
            {uprightLabel(shape, upright)}
          </Group>
        );
      }
      return labelNode(shape, { ...common, x: shape.x, y: shape.y, onDblClick: () => onEditText(shape.id) });
    case "callout": {
      const bubble = calloutBubble(shape, upright ? (orientation?.rotation ?? 0) : 0);
      const filled = Boolean(shape.background);
      return (
        <Group {...common} x={shape.x} y={shape.y} onDblClick={() => onEditText(shape.id)}>
          <KonvaShape
            name="callout-bubble"
            {...bubble}
            fill={filled ? shape.color : "#ffffff"}
            stroke={filled ? undefined : shape.color}
            strokeWidth={calloutOutline(shape.fontSize)}
            sceneFunc={calloutScene(shape, bubble)}
          />
          {uprightLabel({ text: shape.text, fontSize: shape.fontSize, lineHeight: shape.lineHeight, color: filled ? contrastColor(shape.color) : shape.color }, upright)}
        </Group>
      );
    }
    case "step": {
      const label = String(step ?? "");
      return (
        <Group {...common} x={shape.x} y={shape.y}>
          <Group {...(upright ?? {})}>
            <Circle radius={shape.radius} fill={shape.color} stroke="#ffffff" strokeWidth={2} />
            <Text
              text={label}
              fontSize={shape.radius * 1.1}
              fontStyle="bold"
              fill="#ffffff"
              width={shape.radius * 2}
              height={shape.radius * 2}
              offsetX={shape.radius}
              offsetY={shape.radius}
              align="center"
              verticalAlign="middle"
            />
          </Group>
        </Group>
      );
    }
    case "stamp":
      return <StampNode shape={shape} stampImages={stampImages} common={common} upright={upright} onEditText={onEditText} />;
  }
}

export default memo(ShapeNode);
