export interface FakeMedia {
  requests: MediaStreamConstraints[];
  stopped: number;
  disconnect: () => void;
  changeDevices: () => void;
  restore: () => void;
}

export interface FakeMediaOptions {
  devices?: Partial<MediaDeviceInfo>[];
  devicesAfterOpen?: Partial<MediaDeviceInfo>[];
  fail?: { name: string; when?: (constraints: MediaStreamConstraints) => boolean };
}

export function fakeMedia({ devices = [], devicesAfterOpen, fail }: FakeMediaOptions = {}): FakeMedia {
  const fake: FakeMedia = { requests: [],
    stopped: 0,
    disconnect: () => track?.dispatchEvent(new Event("ended")),
    changeDevices: () => mediaDevices.dispatchEvent(new Event("devicechange")),
    restore: () => undefined,
  };
  let opened = false;
  let track: EventTarget | undefined;
  const previous = Object.getOwnPropertyDescriptor(navigator, "mediaDevices");
  const mediaDevices = Object.assign(new EventTarget(), {
    enumerateDevices: () => Promise.resolve((opened && devicesAfterOpen ? devicesAfterOpen : devices) as MediaDeviceInfo[]),
    getUserMedia: (constraints: MediaStreamConstraints) => {
      fake.requests.push(constraints);
      if (fail && (fail.when === undefined || fail.when(constraints))) {
        return Promise.reject(Object.assign(new Error(fail.name), { name: fail.name }));
      }
      opened = true;
      track = Object.assign(new EventTarget(), {
        stop: () => (fake.stopped += 1),
        getSettings: () => ({ deviceId: "opened-camera" }),
      });
      return Promise.resolve({ getTracks: () => [track] } as unknown as MediaStream);
    },
  });
  Object.defineProperty(navigator, "mediaDevices", { value: mediaDevices, configurable: true });
  fake.restore = () => {
    if (previous) Object.defineProperty(navigator, "mediaDevices", previous);
    else delete (navigator as { mediaDevices?: unknown }).mediaDevices;
  };
  return fake;
}

export function camera(deviceId: string, label: string): Partial<MediaDeviceInfo> {
  return { kind: "videoinput", deviceId, label, groupId: "" };
}
