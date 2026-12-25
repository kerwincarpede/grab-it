import { copyImage, pinImage } from "../editor/api";
import { renderCapture } from "../editor/renderCapture";
import { copyShot, pinShot, shotAnnotations, shotImage, type Shot } from "./api";

type Edited = Pick<Shot, "id" | "editedAt">;

export function hasEdits(shot: Edited): boolean {
  return typeof shot.editedAt === "number";
}

export async function drawShot(id: number): Promise<{ png: Uint8Array; editedAt: number | null }> {
  const [image, saved] = await Promise.all([shotImage(id), shotAnnotations(id)]);
  return { png: await renderCapture(image, saved.annotations, saved.scaleFactor), editedAt: saved.editedAt ?? null };
}

export async function renderShot(id: number): Promise<Uint8Array> {
  return (await drawShot(id)).png;
}

export async function copyFinished(shot: Edited): Promise<void> {
  if (!hasEdits(shot)) return copyShot(shot.id);
  await copyImage(await renderShot(shot.id));
}

export async function pinFinished(shot: Edited): Promise<void> {
  if (!hasEdits(shot)) return pinShot(shot.id);
  await pinImage(await renderShot(shot.id));
}
