import { commands } from "../app/bindings";

export function stopSteps(): Promise<void> {
  return commands.stepsBarStop();
}
