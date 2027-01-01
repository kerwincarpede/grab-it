import type { InvokeArgs } from "@tauri-apps/api/core";
import { mockIPC } from "@tauri-apps/api/mocks";
import type { MockCommandHandlers } from "../app/bindings";

type SnakeCase<S extends string> = S extends `${infer Head}${infer Tail}`
  ? `${Head extends Lowercase<Head> ? Head : `_${Lowercase<Head>}`}${SnakeCase<Tail>}`
  : S;

type TypedCommands = {
  [K in keyof MockCommandHandlers as SnakeCase<K & string>]: MockCommandHandlers[K];
};

type ByteCommands = {
  quick_thumbnail: () => ArrayBuffer;
  quick_image: (args: { generation: number }) => ArrayBuffer;
  quick_asset_image: (args: { generation: number; name: string }) => ArrayBuffer;
  pin_image: () => ArrayBuffer;
  overlay_image: () => ArrayBuffer;
  editor_image: () => ArrayBuffer;
  editor_backdrop_image: (args: { path: string }) => ArrayBuffer;
  editor_asset_image: (args: { name: string }) => ArrayBuffer;
  library_thumbnail: (args: { id: number }) => ArrayBuffer;
  library_image: (args: { id: number }) => ArrayBuffer;
  library_asset_image: (args: { id: number; name: string }) => ArrayBuffer;
  guide_image: (args: { capture: string }) => ArrayBuffer;
  guide_asset_image: (args: { capture: string; name: string }) => ArrayBuffer;
  editor_pin: (args: InvokeArgs) => null;
  editor_copy: (args: InvokeArgs) => null;
  editor_export: (args: InvokeArgs) => null;
  library_save_thumbnail: (args: InvokeArgs) => null;
  recording_export: (args: InvokeArgs) => string;
  recording_audition: (args: { fileName: string; startMs: number; endMs: number; cleaned: boolean }) => ArrayBuffer;
  recording_filmstrip: (args: { fileName: string }) => ArrayBuffer;
  recording_frame: (args: { fileName: string; atMs: number }) => ArrayBuffer;
  recording_waveform: (args: { fileName: string; audio: number }) => ArrayBuffer;
  webcam_segment: (args: InvokeArgs) => ArrayBuffer;
  drawing_done: (args: InvokeArgs) => null;
};

type Commands = TypedCommands & ByteCommands;

export type CommandName = keyof Commands;

export type CommandArgs<C extends CommandName> = Parameters<Commands[C]> extends [infer Args]
  ? Args
  : undefined;

export type CommandResult<C extends CommandName> = Awaited<ReturnType<Commands[C]>>;

export type CommandHandlers = {
  [C in CommandName]?: (args: CommandArgs<C>) => CommandResult<C> | Promise<CommandResult<C>>;
};

export type CommandCall = { cmd: string; payload?: InvokeArgs };

export type MockCommandsOptions = {
  shouldMockEvents?: boolean;
  otherwise?: (cmd: string, payload?: InvokeArgs) => unknown;
};

export function mockCommands(
  handlers: CommandHandlers,
  { shouldMockEvents, otherwise }: MockCommandsOptions = {},
): CommandCall[] {
  const calls: CommandCall[] = [];
  const byName = new Map<string, (args: unknown) => unknown>(
    Object.entries(handlers) as [string, (args: unknown) => unknown][],
  );
  mockIPC(
    (cmd, payload) => {
      calls.push({ cmd, payload });
      const handler = byName.get(cmd);
      if (handler) return handler(payload);
      if (otherwise) return otherwise(cmd, payload);
      throw new Error(`No mock for the "${cmd}" command`);
    },
    { shouldMockEvents },
  );
  return calls;
}
