import { commands } from "../app/bindings";

export async function openTarget(target: string): Promise<void> {
  await commands.openTarget(target);
}
