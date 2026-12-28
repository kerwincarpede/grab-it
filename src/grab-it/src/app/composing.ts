const PROCESSED_BY_INPUT_METHOD = 229;

export const isComposing = (event: Pick<KeyboardEvent, "isComposing" | "keyCode">) => event.isComposing || event.keyCode === PROCESSED_BY_INPUT_METHOD;
