import { memo, useMemo } from "react";
import { filmTiles, type Filmstrip, type FilmView } from "./film";

interface ClipFilmProps {
  strip: Filmstrip;
  aspect: number;
  height: number;
  atMs: number;
  startMs: number;
  endMs: number;
  sourceMs: number;
  view: FilmView;
}

function ClipFilm({ strip, aspect, height, atMs, startMs, endMs, sourceMs, view }: ClipFilmProps) {
  const { url, count } = strip;
  const tiles = useMemo(() => filmTiles({ atMs, startMs, endMs, sourceMs }, count, Math.round(height * aspect), view), [atMs, startMs, endMs, sourceMs, count, height, aspect, view]);
  return (
    <div className="clip-film" aria-hidden="true" data-testid="clip-film">
      {tiles.map((tile) => (
        <span
          key={tile.x}
          style={{
            left: tile.x,
            width: tile.width,
            backgroundImage: `url("${url}")`,
            backgroundSize: `${count * 100}% 100%`,
            backgroundPosition: `${count > 1 ? (tile.frame / (count - 1)) * 100 : 0}% 0`,
          }}
        />
      ))}
    </div>
  );
}

export default memo(ClipFilm);
