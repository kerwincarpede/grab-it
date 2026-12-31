#[cfg(not(test))]
pub type Rt = tauri::Wry;
#[cfg(test)]
pub type Rt = tauri::test::MockRuntime;

pub type AppHandle = tauri::AppHandle<Rt>;
pub type WebviewWindow = tauri::WebviewWindow<Rt>;
#[allow(dead_code)]
pub type Window = tauri::Window<Rt>;
pub type MenuItem = tauri::menu::MenuItem<Rt>;
pub type Submenu = tauri::menu::Submenu<Rt>;
#[cfg(not(target_os = "linux"))]
pub type TauriPlugin = tauri::plugin::TauriPlugin<Rt>;
