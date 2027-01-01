use image::RgbaImage;

use crate::{
    capture::Rect,
    x11_shm::{RandrMonitor, listed_monitors, read_without_shm},
};

pub struct Monitor {
    place: RandrMonitor,
    name: String,
    scale: f32,
    on_wayland: Option<xcap::Monitor>,
}

impl Monitor {
    pub fn all() -> Result<Vec<Self>, String> {
        let outputs = xcap::Monitor::all().unwrap_or_default();
        let scale = outputs
            .first()
            .and_then(|output| output.scale_factor().ok())
            .unwrap_or(1.0);
        let wayland = crate::portal::is_wayland();
        Ok(listed_monitors()?
            .into_iter()
            .map(|(place, name)| Self {
                on_wayland: outputs
                    .iter()
                    .filter(|_| wayland)
                    .find(|output| output.id().is_ok_and(|id| place.outputs.contains(&id)))
                    .cloned(),
                place,
                name,
                scale,
            })
            .collect())
    }

    pub fn id(&self) -> Result<u32, String> {
        Ok(self.place.id)
    }

    pub fn name(&self) -> Result<String, String> {
        Ok(self.name.clone())
    }

    pub fn x(&self) -> Result<i32, String> {
        Ok(self.place.rect.x)
    }

    pub fn y(&self) -> Result<i32, String> {
        Ok(self.place.rect.y)
    }

    pub fn width(&self) -> Result<u32, String> {
        Ok(self.place.rect.width)
    }

    pub fn height(&self) -> Result<u32, String> {
        Ok(self.place.rect.height)
    }

    pub fn scale_factor(&self) -> Result<f32, String> {
        Ok(self.scale)
    }

    pub fn is_primary(&self) -> Result<bool, String> {
        Ok(self.place.primary)
    }

    pub fn capture_image(&self) -> Result<RgbaImage, String> {
        match &self.on_wayland {
            Some(output) => output.capture_image().map_err(|err| err.to_string()),
            None => read_without_shm(self.place.rect),
        }
    }

    pub fn capture_region(
        &self,
        x: u32,
        y: u32,
        width: u32,
        height: u32,
    ) -> Result<RgbaImage, String> {
        if let Some(output) = &self.on_wayland {
            return output
                .capture_region(x, y, width, height)
                .map_err(|err| err.to_string());
        }
        let whole = self.place.rect;
        let fits = |from: u32, length: u32, room: u32| {
            from.checked_add(length).is_some_and(|end| end <= room)
        };
        if !fits(x, width, whole.width) || !fits(y, height, whole.height) {
            return Err("the area reaches past the monitor".into());
        }
        read_without_shm(Rect {
            x: whole.x + x as i32,
            y: whole.y + y as i32,
            width,
            height,
        })
    }
}

#[cfg(test)]
mod tests {
    use image::Rgba;
    use x11rb::{
        COPY_DEPTH_FROM_PARENT,
        connection::Connection as _,
        protocol::{
            randr::{self, ConnectionExt as _},
            xproto::{ConnectionExt as _, CreateWindowAux, WindowClass},
        },
        wrapper::ConnectionExt as _,
    };

    use super::*;
    use crate::screen;

    #[test]
    #[ignore = "requires a live X11 display whose monitors it may change (run under Xvfb)"]
    fn live_x11_split_monitor_is_captured_as_both_halves() {
        const LEFT: Rgba<u8> = Rgba([255, 0, 0, 255]);
        const RIGHT: Rgba<u8> = Rgba([0, 0, 255, 255]);
        let (conn, screen) = x11rb::connect(None).unwrap();
        let root = conn.setup().roots[screen].root;
        let output = conn
            .randr_get_monitors(root, true)
            .unwrap()
            .reply()
            .unwrap()
            .monitors[0]
            .outputs[0];
        let halves = [
            ("left", 0, 0x00ff_0000, vec![output]),
            ("right", 640, 0x0000_00ff, vec![]),
        ];
        for (name, x, colour, outputs) in halves {
            let window = conn.generate_id().unwrap();
            let look = CreateWindowAux::new()
                .background_pixel(colour)
                .override_redirect(1);
            conn.create_window(
                COPY_DEPTH_FROM_PARENT,
                window,
                root,
                x,
                0,
                640,
                800,
                0,
                WindowClass::INPUT_OUTPUT,
                0,
                &look,
            )
            .unwrap();
            conn.map_window(window).unwrap();
            let name = conn
                .intern_atom(false, name.as_bytes())
                .unwrap()
                .reply()
                .unwrap()
                .atom;
            conn.randr_set_monitor(
                root,
                randr::MonitorInfo {
                    name,
                    primary: false,
                    automatic: false,
                    x,
                    y: 0,
                    width: 640,
                    height: 800,
                    width_in_millimeters: 169,
                    height_in_millimeters: 211,
                    outputs,
                },
            )
            .unwrap()
            .check()
            .unwrap();
        }
        conn.sync().unwrap();

        let frames = screen::capture_monitors().unwrap();
        let seen: Vec<_> = frames
            .iter()
            .map(|(info, image)| {
                let whole = image.pixels().all(|pixel| pixel == image.get_pixel(0, 0));
                assert!(whole, "{} shows its own half only", info.name);
                let size = (info.width, info.height);
                assert_eq!(image.dimensions(), size);
                (info.name.as_str(), info.x, size, *image.get_pixel(0, 0))
            })
            .collect();
        assert_eq!(
            seen,
            [
                ("left", 0, (640, 800), LEFT),
                ("right", 640, (640, 800), RIGHT),
            ]
        );
        assert_eq!(screen::capture_all().unwrap().dimensions(), (1280, 800));

        let plain = Monitor::all().unwrap()[1].capture_image().unwrap();
        assert_eq!(plain.as_raw(), frames[1].1.as_raw());

        let area = Rect {
            x: 10,
            y: 10,
            width: 100,
            height: 80,
        };
        let mut source = crate::frames::open(&frames[1].0, area, 60, false).unwrap();
        assert_eq!(source.grab().unwrap().image.get_pixel(0, 0), &RIGHT);
    }
}
