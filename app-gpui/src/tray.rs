use tokio::sync::mpsc::UnboundedSender;

use crate::desktop::Event;

#[derive(Clone, Copy)]
pub enum Command {
    Toggle,
    Show,
    Settings,
    Restart,
    Quit,
}

const MENU: [(&str, &str, Command); 4] = [
    ("show", "显示", Command::Show),
    ("settings", "设置", Command::Settings),
    ("restart", "重启", Command::Restart),
    ("quit", "退出", Command::Quit),
];

fn icon() -> Result<image::RgbaImage, String> {
    image::load_from_memory(include_bytes!("../../assets/icons/icon.png"))
        .map(|image| image.resize_exact(32, 32, image::imageops::FilterType::Triangle).into_rgba8())
        .map_err(|error| error.to_string())
}

#[cfg(not(target_os = "linux"))]
pub type Tray = tray_icon::TrayIcon;

#[cfg(not(target_os = "linux"))]
pub fn start(sender: UnboundedSender<Event>) -> Result<Tray, String> {
    use tray_icon::{
        Icon, MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent,
        menu::{Menu, MenuEvent, MenuItem},
    };

    let pixels = icon()?;
    let size = pixels.dimensions();
    let icon = Icon::from_rgba(pixels.into_raw(), size.0, size.1).map_err(|e| e.to_string())?;
    let menu = Menu::new();
    for (id, label, _) in MENU {
        menu.append(&MenuItem::with_id(id, label, true, None)).map_err(|e| e.to_string())?;
    }
    let tray = TrayIconBuilder::new()
        .with_icon(icon)
        .with_tooltip("Code Action")
        .with_menu(Box::new(menu))
        .with_menu_on_left_click(false)
        .build()
        .map_err(|e| e.to_string())?;
    let tray_events = sender.clone();
    let tray_id = tray.id().clone();
    TrayIconEvent::set_event_handler(Some(move |event| {
        if let TrayIconEvent::Click {
            id,
            button: MouseButton::Left,
            button_state: MouseButtonState::Up,
            ..
        } = event
            && id == tray_id
        {
            let _ = tray_events.send(Event::Tray(Command::Toggle));
        }
    }));
    MenuEvent::set_event_handler(Some(std::sync::Arc::new(move |event: MenuEvent| {
        if let Some((_, _, command)) =
            MENU.into_iter().find(|(id, _, _)| *id == event.id().as_ref())
        {
            let _ = sender.send(Event::Tray(command));
        }
    })));
    Ok(tray)
}

#[cfg(target_os = "linux")]
pub type Tray = ksni::Handle<StatusTray>;

#[cfg(target_os = "linux")]
pub struct StatusTray {
    sender: UnboundedSender<Event>,
    icon: ksni::Icon,
}

#[cfg(target_os = "linux")]
impl ksni::Tray for StatusTray {
    fn id(&self) -> String {
        crate::desktop::APP_ID.to_owned()
    }

    fn title(&self) -> String {
        "Code Action".into()
    }

    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        vec![self.icon.clone()]
    }

    fn activate(&mut self, _: i32, _: i32) {
        let _ = self.sender.send(Event::Tray(Command::Toggle));
    }

    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        MENU.into_iter()
            .map(|(_, label, command)| {
                ksni::menu::StandardItem {
                    label: label.into(),
                    activate: Box::new(move |tray: &mut Self| {
                        let _ = tray.sender.send(Event::Tray(command));
                    }),
                    ..Default::default()
                }
                .into()
            })
            .collect()
    }
}

#[cfg(target_os = "linux")]
pub async fn start(sender: UnboundedSender<Event>) -> Result<Tray, String> {
    use ksni::TrayMethods as _;

    let pixels = icon()?;
    let (width, height) = pixels.dimensions();
    let mut data = pixels.into_raw();
    for pixel in data.chunks_exact_mut(4) {
        pixel.rotate_right(1); // StatusNotifierItem uses ARGB32 in network byte order.
    }
    StatusTray { sender, icon: ksni::Icon { width: width as i32, height: height as i32, data } }
        .spawn()
        .await
        .map_err(|e| e.to_string())
}
