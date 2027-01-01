import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { commands, type StepsTally } from "../app/bindings";

export type { StepsTally };

export const STEPS_TAKEN_EVENT = "steps-taken";

export function stopSteps(): Promise<void> {
  return commands.stepsBarStop();
}

export function stepsTaken(): Promise<StepsTally> {
  return commands.stepsBarTaken();
}

export function onStepsTaken(handler: (tally: StepsTally) => void): Promise<UnlistenFn> {
  return listen<StepsTally>(STEPS_TAKEN_EVENT, (event) => handler(event.payload));
}
