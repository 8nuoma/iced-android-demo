//! Visual check for the rendering fixes in this vendored iced copy.
//!
//! The window draws three things a broken build would get wrong:
//! a clipped text label, an SVG over a raster image, and a nested clip region.
//! After the first redraw it saves a screenshot to the path in `PROOF_PATH`.
use iced::widget::canvas::{self, Canvas};
use iced::widget::text::Wrapping;
use iced::widget::{column, container, image, responsive, row, svg, text};
use iced::window::screenshot::Screenshot;
use iced::{
    Color, Element, Fill, Point, Rectangle, Renderer, Size, Subscription, Task,
    Theme, border, window,
};

use std::time::Duration;

use ::image as img;

const ICON: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100"><circle cx="50" cy="50" r="46" fill="#ffd166"/><path d="M50 12 L60 40 L90 44 L67 63 L73 92 L50 77 L27 92 L33 63 L10 44 L40 40 Z" fill="#1b1b1f"/></svg>"##;

const IMAGE_SIZE: u32 = 768;

fn main() -> iced::Result {
    iced::application(Demo::new, Demo::update, Demo::view)
        .title("iced 0.14 rendering fixes")
        .window_size((1100.0, 780.0))
        .theme(|_: &Demo| Theme::TokyoNight)
        .subscription(Demo::subscription)
        .run()
}

#[derive(Default)]
struct Demo {
    ticks: u32,
    saved: Option<String>,
    png: Vec<u8>,
    path: String,
}

#[derive(Debug, Clone)]
enum Message {
    Tick,
    Captured(Screenshot),
}

impl Demo {
    fn new() -> (Self, Task<Message>) {
        let path = std::env::temp_dir().join("iced-responsive-proof.png");

        let _ = img::save_buffer(
            &path,
            &gradient(64),
            64,
            64,
            img::ColorType::Rgba8,
        );

        let png = std::fs::read(&path).unwrap_or_default();

        (
            Self {
                png,
                path: path.display().to_string(),
                ..Self::default()
            },
            Task::none(),
        )
    }

    fn subscription(&self) -> Subscription<Message> {
        iced::time::every(Duration::from_millis(700)).map(|_| Message::Tick)
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Tick => {
                self.ticks += 1;

                if self.ticks == 1 {
                    return window::latest().and_then(|id| {
                        window::resize(id, Size::new(1000.0, 720.0))
                    });
                }

                return window::latest()
                    .and_then(window::screenshot)
                    .map(Message::Captured);
            }
            Message::Captured(screenshot) => {
                let path = std::env::var("PROOF_PATH")
                    .unwrap_or_else(|_| "proof.png".to_owned());

                match img::save_buffer(
                    &path,
                    &screenshot.rgba,
                    screenshot.size.width,
                    screenshot.size.height,
                    img::ColorType::Rgba8,
                ) {
                    Ok(()) => {
                        println!("saved {path}");
                        self.saved = Some(path);
                    }
                    Err(error) => eprintln!("could not save {path}: {error}"),
                }

                return iced::exit();
            }
        }
    }

    fn view(&self) -> Element<'_, Message> {
        let scene = Canvas::new(Scene).width(Fill).height(Fill);

        let long_label = container(
            text(
                "这段很长的中文文本应该在 260 像素处被裁掉，绝不能压到右边标签",
            )
            .size(22)
            .wrapping(Wrapping::None),
        )
        .width(260)
        .height(40)
        .style(boxed);

        let right_label = container(
            text("RIGHT LABEL")
                .size(22)
                .color(Color::from_rgb(1.0, 0.85, 0.3)),
        )
        .height(40)
        .style(boxed);

        let result = text(format!(
            "saved: {}",
            self.saved.as_deref().unwrap_or("pending")
        ))
        .size(12);

        let mini = Canvas::new(Mini).width(120).height(120);

        // Both images are rebuilt on every layout pass, like the
        // `responsive` report that exposed the asynchronous upload path
        let responsive_row = responsive(|_| {
            row![
                iced::widget::image(image::Handle::from_path(
                    self.path.as_str(),
                ))
                .width(80)
                .height(80),
                iced::widget::image(image::Handle::from_bytes(
                    self.png.clone(),
                ))
                .width(80)
                .height(80),
            ]
            .spacing(8)
            .into()
        })
        .width(180)
        .height(80);

        let content = column![
            scene,
            responsive_row,
            row![long_label, right_label, mini].spacing(8),
            result
        ]
        .spacing(10)
        .padding(12);

        container(content).width(Fill).height(Fill).into()
    }
}

fn boxed(theme: &Theme) -> container::Style {
    let _ = theme;

    container::Style {
        background: Some(Color::from_rgb(0.14, 0.14, 0.18).into()),
        border: border::rounded(3),
        ..container::Style::default()
    }
}

struct Scene;

impl canvas::Program<Message> for Scene {
    type State = canvas::Cache;

    fn draw(
        &self,
        cache: &canvas::Cache,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: iced::mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        vec![cache.draw(renderer, bounds.size(), |frame| {
            // The image handle is recreated on every rebuild, like the
            // report that exposed the asynchronous upload path
            let handle = image::Handle::from_rgba(
                IMAGE_SIZE,
                IMAGE_SIZE,
                gradient(IMAGE_SIZE),
            );

            let image_bounds = Rectangle::new(
                bounds.position(),
                Size::new(bounds.width, bounds.height * 0.6),
            );

            frame.draw_image(image_bounds, canvas::Image::new(handle));

            // An SVG over a raster image, which used to draw underneath it
            let icon = svg::Handle::from_memory(ICON.as_bytes().to_vec());

            frame.draw_svg(
                Rectangle::new(Point::new(28.0, 28.0), Size::new(140.0, 140.0)),
                &icon,
            );

            // A region smaller than what is drawn into it
            let clip = Rectangle::new(
                Point::new(30.0, image_bounds.height + 20.0),
                Size::new(260.0, 96.0),
            );

            frame.with_clip(clip, |frame| {
                frame.fill_rectangle(
                    clip.position(),
                    Size::new(260.0, 420.0),
                    Color::from_rgb(1.0, 0.25, 0.2),
                );
            });

            frame.fill_rectangle(
                clip.position(),
                Size::new(260.0, 2.0),
                Color::WHITE,
            );

            frame.fill_rectangle(
                Point::new(clip.x, clip.y + clip.height - 2.0),
                Size::new(260.0, 2.0),
                Color::WHITE,
            );
        })]
    }
}

struct Mini;

impl canvas::Program<Message> for Mini {
    type State = canvas::Cache;

    fn draw(
        &self,
        cache: &canvas::Cache,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: iced::mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        vec![cache.draw(renderer, bounds.size(), |frame| {
            frame.fill(
                &canvas::Path::rectangle(Point::ORIGIN, bounds.size()),
                Color::from_rgb(0.1, 0.6, 0.2),
            );

            frame.fill(
                &canvas::Path::circle(frame.center(), bounds.width * 0.3),
                Color::from_rgb(1.0, 0.2, 0.1),
            );
        })]
    }
}

fn gradient(size: u32) -> Vec<u8> {
    let mut pixels = Vec::with_capacity((size * size * 4) as usize);

    for y in 0..size {
        for x in 0..size {
            let red = (x * 255 / size) as u8;
            let green = (y * 255 / size) as u8;
            let blue = (((x + y) * 255) / (2 * size)) as u8;

            pixels.extend_from_slice(&[red, green, blue, 255]);
        }
    }

    pixels
}
