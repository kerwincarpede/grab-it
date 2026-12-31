import { playsFromBlob } from "./api";
import "./playback.css";

interface LoadingNoticeProps {
  share: number | null;
}

export function LoadingNotice({ share }: LoadingNoticeProps) {
  return (
    <p className="preview-notice preview-loading" role="status" aria-label="Preview">
      Loading recording…{share === null ? "" : ` ${Math.floor(share * 100)}%`}
    </p>
  );
}

interface UnplayableNoticeProps {
  install: string | null;
}

export function UnplayableNotice({ install }: UnplayableNoticeProps) {
  return (
    <section className="preview-notice" aria-label="Preview">
      <strong>This recording can’t be played here</strong>
      {install ? (
        <>
          <p>Install the missing video player, then restart Grab-it:</p>
          <code>{install}</code>
        </>
      ) : (
        playsFromBlob() && <p>Install GStreamer’s libav and “bad” plugins, then restart Grab-it.</p>
      )}
      <p>You can still edit and export it.</p>
    </section>
  );
}
