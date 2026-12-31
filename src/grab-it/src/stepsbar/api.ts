import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { commands } from "../app/bindings";

export const STEPS_TAKEN_EVENT = "steps-taken";

export function stopSteps(): Promise<void> {
  return commands.stepsBarStop();
}

export function stepsTaken(): Promise<number> {
  return commands.stepsBarTaken();
}

export function onStepsTaken(handler: (steps: number) => void): Promise<UnlistenFn> {
  return listen<number>(STEPS_TAKEN_EVENT, (event) => handler(event.payload));
}
