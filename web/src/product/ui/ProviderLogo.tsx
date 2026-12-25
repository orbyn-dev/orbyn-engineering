import { useEffect, useId, useSyncExternalStore, type CSSProperties } from "react";
import "./providerLogo.css";
import { CORE_BRAND_MARKS, type CoreProviderBrand } from "./providerLogos/coreMarks";
import {
  isOllamaProxyModel,
  isPreviewProvider,
  PROVIDER_BRAND_LABELS,
  resolveProviderBrand,
} from "./providerLogos/resolve";
import type {
  AdaptivePaint,
  ProviderBrand,
  ProviderIconGradient,
  ProviderIconSpec,
  ProviderIdentity,
  ProviderLogoSize,
  ProviderLogoTarget,
  ProviderPaint,
} from "./providerLogos/types";

export {
  isOllamaProxyModel,
  isPreviewProvider,
  PROVIDER_BRAND_LABELS,
  resolveProviderBrand,
};
export type {
  ProviderBrand,
  ProviderIdentity,
  ProviderLogoSize,
  ProviderLogoTarget,
};

export interface ProviderLogoProps {
  provider?: string | null;
  engine?: ProviderIdentity | null;
  size?: ProviderLogoSize;
  label?: string;
  title?: string;
  decorative?: boolean;
  className?: string;
}

type ExtendedBrandMarks = Partial<Record<ProviderBrand, ProviderIconSpec>>;

let loadedExtendedMarks: ExtendedBrandMarks | null = null;
let extendedMarksPromise: Promise<ExtendedBrandMarks> | null = null;
const extendedMarksListeners = new Set<() => void>();

function isCoreBrand(brand: ProviderBrand): brand is CoreProviderBrand {
  return Object.hasOwn(CORE_BRAND_MARKS, brand);
}

function subscribeExtendedMarks(listener: () => void) {
  extendedMarksListeners.add(listener);
  return () => {
    extendedMarksListeners.delete(listener);
  };
}

function getExtendedMarksSnapshot() {
  return loadedExtendedMarks;
}

export function loadExtendedBrandMarks(): Promise<ExtendedBrandMarks> {
  if (loadedExtendedMarks) return Promise.resolve(loadedExtendedMarks);
  extendedMarksPromise ??= import("./providerLogos/extendedMarks")
    .then((module) => {
      loadedExtendedMarks = module.EXTENDED_BRAND_MARKS;
      for (const listener of extendedMarksListeners) listener();
      return loadedExtendedMarks;
    })
    .catch((error: unknown) => {
      extendedMarksPromise = null;
      throw error;
    });
  return extendedMarksPromise;
}

function isAdaptivePaint(paint: ProviderPaint | undefined): paint is AdaptivePaint {
  return typeof paint === "object" && paint !== null;
}

interface PaintAttrs {
  fill?: string;
  stroke?: string;
  "data-logo-fill"?: "adaptive";
  "data-logo-stroke"?: "adaptive";
  style?: CSSProperties;
}

function buildPaintAttrs(
  fill: ProviderPaint | undefined,
  stroke: ProviderPaint | undefined,
  defaultFill: ProviderPaint | undefined,
  gradientRef: string | undefined,
): PaintAttrs {
  const attrs: PaintAttrs = {};
  const vars: Record<string, string> = {};

  if (gradientRef) {
    attrs.fill = `url(#${gradientRef})`;
  } else {
    const resolvedFill = fill ?? defaultFill;
    if (isAdaptivePaint(resolvedFill)) {
      attrs.fill = resolvedFill.light;
      attrs["data-logo-fill"] = "adaptive";
      vars["--pl-light"] = resolvedFill.light;
      vars["--pl-dark"] = resolvedFill.dark;
    } else if (resolvedFill !== undefined) {
      attrs.fill = resolvedFill;
    }
  }

  if (isAdaptivePaint(stroke)) {
    attrs.stroke = stroke.light;
    attrs["data-logo-stroke"] = "adaptive";
    vars["--pl-stroke-light"] = stroke.light;
    vars["--pl-stroke-dark"] = stroke.dark;
  } else if (stroke !== undefined) {
    attrs.stroke = stroke;
  }

  if (Object.keys(vars).length > 0) {
    attrs.style = vars as CSSProperties;
  }

  return attrs;
}

function renderGradient(gradient: ProviderIconGradient, scopedId: string) {
  const stops = gradient.stops.map((stop, index) => (
    <stop
      key={index}
      offset={stop.offset}
      stopColor={stop.color}
      stopOpacity={stop.opacity}
    />
  ));

  if (gradient.kind === "radial") {
    return (
      <radialGradient
        key={scopedId}
        id={scopedId}
        cx={gradient.cx}
        cy={gradient.cy}
        r={gradient.r}
        fx={gradient.fx}
        fy={gradient.fy}
        gradientUnits={gradient.gradientUnits}
      >
        {stops}
      </radialGradient>
    );
  }

  return (
    <linearGradient
      key={scopedId}
      id={scopedId}
      x1={gradient.x1}
      y1={gradient.y1}
      x2={gradient.x2}
      y2={gradient.y2}
      gradientUnits={gradient.gradientUnits}
    >
      {stops}
    </linearGradient>
  );
}

export function ProviderLogo({
  provider,
  engine,
  size = 14,
  label,
  title,
  decorative = false,
  className,
}: ProviderLogoProps) {
  const rawId = useId();
  const idPrefix = rawId.replace(/[^a-zA-Z0-9_-]/g, "");

  let brand: ProviderBrand = "custom";
  if (engine) {
    brand = resolveProviderBrand(engine);
    if (brand === "custom" && provider) {
      brand = resolveProviderBrand(provider);
    }
  } else if (provider) {
    brand = resolveProviderBrand(provider);
  }

  const extendedMarks = useSyncExternalStore(
    subscribeExtendedMarks,
    getExtendedMarksSnapshot,
    getExtendedMarksSnapshot,
  );
  const needsExtended = !isCoreBrand(brand) && !extendedMarks;

  useEffect(() => {
    if (!needsExtended) return;
    void loadExtendedBrandMarks().catch(() => {
      /* The custom fallback mark stays visible if the extended mark chunk cannot load. */
    });
  }, [needsExtended]);

  const spec = isCoreBrand(brand)
    ? CORE_BRAND_MARKS[brand]
    : (extendedMarks?.[brand] ?? CORE_BRAND_MARKS.custom);
  const accessibleLabel = label ?? PROVIDER_BRAND_LABELS[brand];
  const titleText = title ?? accessibleLabel;
  const scopeId = (localId: string) => `${idPrefix}-${localId}`;

  return (
    <svg
      className={
        className
          ? `provider-logo provider-logo-${size} ${className}`
          : `provider-logo provider-logo-${size}`
      }
      width={size}
      height={size}
      viewBox={spec.viewBox}
      preserveAspectRatio="xMidYMid meet"
      data-provider={brand}
      focusable="false"
      role={decorative ? undefined : "img"}
      aria-label={decorative ? undefined : accessibleLabel}
      aria-hidden={decorative ? "true" : undefined}
    >
      {decorative ? null : <title>{titleText}</title>}
      {spec.gradients && spec.gradients.length > 0 ? (
        <defs>
          {spec.gradients.map((gradient) => renderGradient(gradient, scopeId(gradient.id)))}
        </defs>
      ) : null}
      {spec.rects?.map((rect, index) => (
        <rect
          key={`r-${index}`}
          x={rect.x}
          y={rect.y}
          width={rect.width}
          height={rect.height}
          rx={rect.rx}
          ry={rect.ry}
          strokeWidth={rect.strokeWidth}
          {...buildPaintAttrs(
            rect.fill,
            rect.stroke,
            spec.defaultFill,
            rect.gradientId ? scopeId(rect.gradientId) : undefined,
          )}
        />
      ))}
      {spec.paths?.map((path, index) => (
        <path
          key={`p-${index}`}
          d={path.d}
          fillRule={path.fillRule}
          clipRule={path.fillRule}
          strokeWidth={path.strokeWidth}
          strokeLinecap={path.strokeLinecap}
          strokeLinejoin={path.strokeLinejoin}
          opacity={path.opacity}
          {...buildPaintAttrs(
            path.fill,
            path.stroke,
            spec.defaultFill,
            path.gradientId ? scopeId(path.gradientId) : undefined,
          )}
        />
      ))}
    </svg>
  );
}
