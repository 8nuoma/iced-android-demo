//! A music player styled after a phone's now-playing screen.
//!
//! Tracks are synthesized at startup and the artwork is generated in memory,
//! so the crate carries no binary assets.
use std::path::PathBuf;
use std::time::Duration;

use iced::border::Radius;
use iced::widget::{
    button, canvas, column, container, image, progress_bar, row, text,
};
use iced::{
    Alignment, Border, Center, Color, Element, Fill, Font, Length, Point,
    Rectangle, Shadow, Size, Subscription, Task, Theme, mouse,
};

mod audio;
mod wav;

/// Runs the music player.
pub fn run() -> iced::Result {
    iced::application(MusicPlayer::new, MusicPlayer::update, MusicPlayer::view)
        .title("Now Playing")
        // No system fonts exist on Android, so the generic family would
        // resolve to the icon font and every character becomes `.notdef`.
        .default_font(Font {
            family: iced::font::Family::Name("Fira Sans"),
            ..Font::DEFAULT
        })
        .theme(Theme::Dark)
        .antialiasing(false)
        .subscription(MusicPlayer::subscription)
        .run()
}

/// A track that is generated on disk when the player starts.
struct Track {
    title: &'static str,
    artist: &'static str,
    album: &'static str,
    notes: &'static [(f32, u32)],
    tempo: f32,
    artwork: (Color, Color),
}

const TRACKS: &[Track] = &[
    Track {
        title: "Morning Ladder",
        artist: "Sine Quartet",
        album: "Analog Days",
        tempo: 3.4,
        artwork: (
            Color::from_rgb(0.98, 0.45, 0.36),
            Color::from_rgb(0.55, 0.15, 0.45),
        ),
        notes: &[
            (523.25, 260),
            (659.25, 260),
            (783.99, 260),
            (1046.50, 420),
            (783.99, 260),
            (659.25, 260),
            (523.25, 520),
            (392.00, 520),
        ],
    },
    Track {
        title: "Low Tide",
        artist: "Sine Quartet",
        album: "Analog Days",
        tempo: 4.1,
        artwork: (
            Color::from_rgb(0.20, 0.55, 0.85),
            Color::from_rgb(0.05, 0.15, 0.35),
        ),
        notes: &[
            (261.63, 420),
            (329.63, 420),
            (392.00, 620),
            (329.63, 420),
            (261.63, 820),
        ],
    },
    Track {
        title: "Neon Staircase",
        artist: "Sine Quartet",
        album: "Analog Days",
        tempo: 2.9,
        artwork: (
            Color::from_rgb(0.60, 0.35, 0.95),
            Color::from_rgb(0.15, 0.30, 0.75),
        ),
        notes: &[
            (440.00, 180),
            (554.37, 180),
            (659.25, 180),
            (880.00, 180),
            (659.25, 180),
            (554.37, 180),
            (440.00, 360),
            (329.63, 360),
            (440.00, 540),
        ],
    },
];

struct MusicPlayer {
    audio: audio::Audio,
    current: usize,
    playing: bool,
    position: f32,
    duration: f32,
    covers: Vec<image::Handle>,
}

impl MusicPlayer {
    fn new() -> Self {
        let directory = data_directory();

        // Rendering once per track keeps the first frame cheap and the files
        // identical between runs.
        for (index, track) in TRACKS.iter().enumerate() {
            let path = track_path(&directory, index);

            if !path.exists() {
                let rendered = wav::render(track.notes, track.tempo);

                if let Err(error) = std::fs::write(&path, rendered) {
                    log_line(&format!("Cannot write {path:?}: {error}"));
                }
            }
        }

        let mut audio = audio::Audio::new();
        let _ = audio.load(&track_path(&directory, 0));

        let covers = TRACKS
            .iter()
            .enumerate()
            .map(|(index, track)| render_cover(index, track.artwork))
            .collect();

        Self {
            audio,
            current: 0,
            playing: false,
            position: 0.0,
            duration: track_length(&TRACKS[0]),
            covers,
        }
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::TogglePlay => {
                self.playing = !self.playing;

                if self.playing {
                    self.audio.play();
                } else {
                    self.audio.pause();
                }
            }
            Message::Next => {
                let next = (self.current + 1) % TRACKS.len();
                self.open(next);
            }
            Message::Previous => {
                let previous = (self.current + TRACKS.len() - 1) % TRACKS.len();
                self.open(previous);
            }
            Message::Select(index) => self.open(index),
            Message::Seeked(ratio) => {
                self.position = ratio * self.duration;
                self.audio.seek_ms(self.position as u64);
            }
            Message::Tick => {
                self.position += 0.25;

                if self.position >= self.duration {
                    let next = (self.current + 1) % TRACKS.len();
                    self.open(next);
                }
            }
        }

        Task::none()
    }

    fn open(&mut self, index: usize) {
        let directory = data_directory();

        self.current = index;
        self.position = 0.0;
        self.duration = track_length(&TRACKS[index]);

        let _ = self.audio.load(&track_path(&directory, index));

        if self.playing {
            self.audio.play();
        }
    }

    fn subscription(&self) -> Subscription<Message> {
        if self.playing {
            iced::time::every(Duration::from_millis(250)).map(|_| Message::Tick)
        } else {
            Subscription::none()
        }
    }

    fn view(&self) -> Element<'_, Message> {
        let track = &TRACKS[self.current];

        let artwork = container(
            image(self.covers[self.current].clone())
                .width(Length::Fixed(248.0))
                .height(Length::Fixed(248.0)),
        )
        .style(|_| container::Style {
            border: Border {
                radius: Radius::from(18),
                ..Border::default()
            },
            shadow: Shadow {
                color: Color::from_rgba(0.0, 0.0, 0.0, 0.45),
                offset: iced::Vector::new(0.0, 12.0),
                blur_radius: 32.0,
            },
            ..container::Style::default()
        });

        let titles =
            column![text(track.title).size(24), text(track.artist).size(15),]
                .spacing(4)
                .width(Fill);

        let ratio = (self.position / self.duration).clamp(0.0, 1.0);

        let progress = column![
            progress_bar(0.0..=1.0, ratio).length(Length::Fill),
            row![
                text(format_time(self.position)).size(12),
                container(Element::from(text(""))).width(Fill),
                text(format_time(self.duration)).size(12),
            ]
            .width(Fill)
            .spacing(8),
        ]
        .spacing(6);

        let transport = row![
            Icon::Previous.into_button(Message::Previous, 34.0),
            Icon::choosing(self.playing).into_button(Message::TogglePlay, 74.0),
            Icon::Next.into_button(Message::Next, 34.0),
        ]
        .spacing(30)
        .align_y(Alignment::Center);

        let mut playlist = column![].spacing(6);

        for (index, entry) in TRACKS.iter().enumerate() {
            let current = index == self.current;

            let subtitle = if current {
                format!(
                    "{}  -  {}",
                    entry.album,
                    if self.playing { "Playing" } else { "Paused" }
                )
            } else {
                entry.album.to_string()
            };

            let label = row![
                container(
                    image(self.covers[index].clone())
                        .width(Length::Fixed(44.0))
                        .height(Length::Fixed(44.0))
                )
                .style(|_| container::Style {
                    border: Border {
                        radius: Radius::from(10),
                        ..Border::default()
                    },
                    ..container::Style::default()
                }),
                column![text(entry.title).size(15), text(subtitle).size(11),]
                    .spacing(2)
                    .width(Fill),
            ]
            .spacing(12)
            .align_y(Alignment::Center)
            .width(Fill);

            playlist = playlist.push(
                button(label)
                    .on_press(Message::Select(index))
                    .width(Fill)
                    .padding(8)
                    .style(if current {
                        button::primary
                    } else {
                        button::secondary
                    }),
            );
        }

        let content = column![
            container(artwork).center_x(Fill),
            titles,
            progress,
            container(transport).center_x(Fill),
            text("Up Next").size(13),
            playlist,
        ]
        .spacing(20)
        .padding(24)
        .width(Fill);

        content.into()
    }
}

/// Transport icons drawn with the canvas renderer. The bundled font has no
/// media glyphs, and a drawn triangle matches how a phone music player looks.
#[derive(Debug, Clone, Copy)]
enum Icon {
    Play,
    Pause,
    Previous,
    Next,
}

impl Icon {
    fn choosing(playing: bool) -> Self {
        if playing { Self::Pause } else { Self::Play }
    }

    fn into_button(
        self,
        message: Message,
        size: f32,
    ) -> Element<'static, Message> {
        button(
            canvas(self)
                .width(Length::Fixed(size))
                .height(Length::Fixed(size)),
        )
        .on_press(message)
        .padding(0)
        .style(button::text)
        .into()
    }
}

impl canvas::Program<Message> for Icon {
    type State = ();

    fn draw(
        &self,
        _state: &(),
        renderer: &iced::Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        let mut frame = canvas::Frame::new(renderer, bounds.size());

        let center = frame.center();
        let radius = bounds.width.min(bounds.height) / 2.0;
        let white = Color::WHITE;
        let dark = Color::from_rgb(0.06, 0.06, 0.07);

        match self {
            Icon::Play => {
                frame.fill(&canvas::Path::circle(center, radius), white);

                let triangle = canvas::Path::new(|path| {
                    path.move_to(Point::new(
                        center.x - radius * 0.24,
                        center.y - radius * 0.38,
                    ));
                    path.line_to(Point::new(
                        center.x - radius * 0.24,
                        center.y + radius * 0.38,
                    ));
                    path.line_to(Point::new(
                        center.x + radius * 0.42,
                        center.y,
                    ));
                    path.close();
                });

                frame.fill(&triangle, dark);
            }
            Icon::Pause => {
                frame.fill(&canvas::Path::circle(center, radius), white);

                let width = radius * 0.17;
                let height = radius * 0.76;

                for offset in [-0.28_f32, 0.11] {
                    frame.fill_rectangle(
                        Point::new(
                            center.x + radius * offset,
                            center.y - height / 2.0,
                        ),
                        Size::new(width, height),
                        dark,
                    );
                }
            }
            Icon::Previous | Icon::Next => {
                let direction = if matches!(self, Icon::Previous) {
                    -1.0
                } else {
                    1.0
                };

                let triangle = canvas::Path::new(|path| {
                    let x = center.x + direction * radius * 0.10;

                    path.move_to(Point::new(
                        x - direction * radius * 0.36,
                        center.y - radius * 0.44,
                    ));
                    path.line_to(Point::new(
                        x - direction * radius * 0.36,
                        center.y + radius * 0.44,
                    ));
                    path.line_to(Point::new(
                        x + direction * radius * 0.40,
                        center.y,
                    ));
                    path.close();
                });

                frame.fill(&triangle, white);

                let bar = if direction > 0.0 { -0.52 } else { 0.38 };

                frame.fill_rectangle(
                    Point::new(
                        center.x + radius * bar,
                        center.y - radius * 0.44,
                    ),
                    Size::new(radius * 0.13, radius * 0.88),
                    white,
                );
            }
        }

        vec![frame.into_geometry()]
    }
}

#[derive(Debug, Clone, Copy)]
enum Message {
    TogglePlay,
    Next,
    Previous,
    Select(usize),
    Seeked(f32),
    Tick,
}

fn track_length(track: &Track) -> f32 {
    track
        .notes
        .iter()
        .map(|(_, milliseconds)| *milliseconds as f32 * track.tempo)
        .sum::<f32>()
        / 1000.0
}

fn format_time(seconds: f32) -> String {
    let total = seconds.max(0.0) as u32;

    format!("{}:{:02}", total / 60, total % 60)
}

/// Draws a soft diagonal gradient so each track has recognisable artwork.
fn render_cover(index: usize, colors: (Color, Color)) -> image::Handle {
    const SIDE: u32 = 256;

    let (start, end) = colors;
    let mut pixels = Vec::with_capacity((SIDE * SIDE * 4) as usize);

    for y in 0..SIDE {
        for x in 0..SIDE {
            let horizontal = x as f32 / SIDE as f32;
            let vertical = y as f32 / SIDE as f32;

            let mut blend =
                (horizontal * 0.65 + vertical * 0.35).clamp(0.0, 1.0);

            // A gentle sheen keeps the flat gradient from looking like a bug.
            let sheen = ((horizontal - 0.5).abs() * (1.4 + index as f32 * 0.2))
                .min(1.0);

            blend = (blend * 0.9 + sheen * 0.1).clamp(0.0, 1.0);

            let channel =
                |a: f32, b: f32| ((a + (b - a) * blend) * 255.0) as u8;

            pixels.push(channel(start.r, end.r));
            pixels.push(channel(start.g, end.g));
            pixels.push(channel(start.b, end.b));
            pixels.push(255);
        }
    }

    image::Handle::from_rgba(SIDE, SIDE, pixels)
}

fn data_directory() -> PathBuf {
    #[cfg(target_os = "android")]
    {
        if let Some(path) = DATA_DIRECTORY.get() {
            return path.clone();
        }
    }

    std::env::temp_dir().join("iced-music-player")
}

#[cfg(target_os = "android")]
static DATA_DIRECTORY: std::sync::OnceLock<PathBuf> =
    std::sync::OnceLock::new();

/// Entry point used by the Android activity.
#[cfg(target_os = "android")]
#[allow(unsafe_code, improper_ctypes_definitions)]
#[unsafe(no_mangle)]
pub extern "C" fn android_main(
    app: winit::platform::android::activity::AndroidApp,
) {
    android_logger::init_once(
        android_logger::Config::default()
            .with_max_level(log::LevelFilter::Info),
    );

    if let Some(path) = app.internal_data_path() {
        let _ = DATA_DIRECTORY.set(path);
    }

    iced::android::set_app(app);

    if let Err(error) = run() {
        log::error!("iced failed to start: {error}");
    }
}

fn track_path(directory: &PathBuf, index: usize) -> PathBuf {
    let _ = std::fs::create_dir_all(directory);

    directory.join(format!("track-{index}.wav"))
}

#[cfg(target_os = "android")]
fn log_line(message: &str) {
    log::error!("{message}");
}

#[cfg(not(target_os = "android"))]
fn log_line(message: &str) {
    eprintln!("{message}");
}
