import { useState, type ReactNode } from "react";
import TimelineRow from "./TimelineRow";
import TrackHead from "./TrackHead";
import TrackRow, { type Drop, type TrackRowProps } from "./TrackRow";
import { isMain } from "./tracks";

interface TrackRowsProps extends Omit<TrackRowProps, "track" | "drop" | "onDrop"> {
  main: ReactNode;
  children: ReactNode;
}

export default function TrackRows({ main, children, ...props }: TrackRowsProps) {
  const [drop, setDrop] = useState<Drop | null>(null);
  const { tracks } = props.timeline;
  const row = (track: (typeof tracks)[number]) => <TrackRow key={track.id} {...props} track={track} drop={drop} onDrop={setDrop} />;
  const { disabled, onRename, onLock, onSound, onRemove, onSelectTrack } = props;
  return (
    <>
      {tracks
        .filter((track) => track.kind === "video")
        .map((track) =>
          isMain(track) ? (
            <TimelineRow
              key={track.id}
              className="track-row track-row-main"
              data-kind="video"
              data-locked={track.locked ? "true" : undefined}
              head={<TrackHead track={track} selected={false} disabled={disabled} onRename={onRename} onLock={onLock} onSound={onSound} onRemove={onRemove} onSelect={onSelectTrack} />}
            >
              {main}
            </TimelineRow>
          ) : (
            row(track)
          ),
        )}
      {children}
      {tracks.filter((track) => track.kind === "audio").map(row)}
    </>
  );
}
