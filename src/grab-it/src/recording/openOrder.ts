export function opened(sources: readonly string[], shown: string, isReady: (source: string) => boolean): string[] {
  const next = isReady(shown) ? sources.find((source) => !isReady(source)) : shown;
  return sources.filter((source) => source === shown || source === next || isReady(source));
}
