//! A calculator styled after Android 14 with Material You colours.
//!
//! Keys are fixed squares so the fully rounded border draws a circle, and the
//! pad is centred instead of being stretched to the screen edges.
use iced::border::Radius;
use iced::widget::{button, column, container, row, text};
use iced::{
    Alignment, Border, Center, Color, Element, Fill, Font, Length, Shadow,
    Task, Theme,
};

/// Runs the calculator.
pub fn run() -> iced::Result {
    iced::application(Calculator::new, Calculator::update, Calculator::view)
        .title("Calculator")
        // Android exposes no system fonts, so the generic family would resolve
        // to the bundled icon font and every character becomes `.notdef`.
        .default_font(Font {
            family: iced::font::Family::Name("Fira Sans"),
            ..Font::DEFAULT
        })
        .theme(Theme::Dark)
        .antialiasing(false)
        .run()
}

const BACKGROUND: Color = Color::from_rgb(0.075, 0.075, 0.086);
const DISPLAY: Color = Color::from_rgb(0.902, 0.882, 0.898);
const NUMBER_KEY: Color = Color::from_rgb(0.165, 0.165, 0.184);
const FUNCTION_KEY: Color = Color::from_rgb(0.227, 0.227, 0.251);
const ACCENT: Color = Color::from_rgb(0.816, 0.737, 1.0);
const ON_ACCENT: Color = Color::from_rgb(0.114, 0.106, 0.125);

/// One key cell. The pad is four cells wide, which fits a phone in portrait.
const KEY: f32 = 64.0;
const GAP: f32 = 10.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Operator {
    Add,
    Subtract,
    Multiply,
    Divide,
}

impl Operator {
    fn apply(self, left: f64, right: f64) -> f64 {
        match self {
            Self::Add => left + right,
            Self::Subtract => left - right,
            Self::Multiply => left * right,
            Self::Divide => {
                if right == 0.0 {
                    f64::NAN
                } else {
                    left / right
                }
            }
        }
    }
}

struct Calculator {
    display: String,
    accumulator: Option<f64>,
    pending: Option<Operator>,
    fresh: bool,
}

impl Calculator {
    fn new() -> Self {
        Self {
            display: String::from("0"),
            accumulator: None,
            pending: None,
            fresh: true,
        }
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Digit(digit) => self.push_digit(digit),
            Message::Dot => self.push_dot(),
            Message::Clear => self.clear(),
            Message::Delete => self.delete(),
            Message::Negate => self.negate(),
            Message::Operator(operator) => self.operator(operator),
            Message::Equals => self.equals(),
        }

        Task::none()
    }

    fn push_digit(&mut self, digit: char) {
        if self.fresh || self.display == "0" {
            self.display.clear();
            self.fresh = false;
        }

        if self.display.len() < 12 {
            self.display.push(digit);
        }
    }

    fn push_dot(&mut self) {
        if self.fresh {
            self.display.clear();
            self.fresh = false;
        }

        if !self.display.contains('.') {
            if self.display.is_empty() {
                self.display.push('0');
            }

            self.display.push('.');
        }
    }

    fn clear(&mut self) {
        self.display = String::from("0");
        self.accumulator = None;
        self.pending = None;
        self.fresh = true;
    }

    fn delete(&mut self) {
        if self.fresh {
            return;
        }

        let _ = self.display.pop();

        if self.display.is_empty() || self.display == "-" {
            self.display = String::from("0");
            self.fresh = true;
        }
    }

    fn negate(&mut self) {
        if self.display.starts_with('-') {
            let _ = self.display.remove(0);
        } else if self.display != "0" {
            let _ = self.display.insert(0, '-');
        }
    }

    fn operator(&mut self, operator: Operator) {
        let value = self.current();

        if let (Some(accumulator), Some(pending)) =
            (self.accumulator, self.pending)
        {
            let result = pending.apply(accumulator, value);
            self.display = format_value(result);
            self.accumulator = Some(result);
        } else {
            self.accumulator = Some(value);
        }

        self.pending = Some(operator);
        self.fresh = true;
    }

    fn equals(&mut self) {
        let value = self.current();

        let result = match (self.accumulator, self.pending) {
            (Some(accumulator), Some(pending)) => {
                pending.apply(accumulator, value)
            }
            _ => value,
        };

        self.display = format_value(result);
        self.accumulator = None;
        self.pending = None;
        self.fresh = true;
    }

    fn current(&self) -> f64 {
        self.display.parse().unwrap_or(0.0)
    }

    fn view(&self) -> Element<'_, Message> {
        let display = container(
            text(self.display.clone())
                .size(62)
                .width(Fill)
                .align_x(Alignment::End),
        )
        .width(Fill)
        .height(Length::Fixed(170.0))
        .align_y(Alignment::End)
        .padding([0, 6]);
        let pad = column![
            key_row(vec![
                Key::function("AC", Message::Clear),
                Key::function("DEL", Message::Delete),
                Key::function("+/-", Message::Negate),
                Key::operator("/", Message::Operator(Operator::Divide)),
            ]),
            key_row(vec![
                Key::number("7", Message::Digit('7')),
                Key::number("8", Message::Digit('8')),
                Key::number("9", Message::Digit('9')),
                Key::operator("*", Message::Operator(Operator::Multiply)),
            ]),
            key_row(vec![
                Key::number("4", Message::Digit('4')),
                Key::number("5", Message::Digit('5')),
                Key::number("6", Message::Digit('6')),
                Key::operator("-", Message::Operator(Operator::Subtract)),
            ]),
            key_row(vec![
                Key::number("1", Message::Digit('1')),
                Key::number("2", Message::Digit('2')),
                Key::number("3", Message::Digit('3')),
                Key::operator("+", Message::Operator(Operator::Add)),
            ]),
            key_row(vec![
                Key::number("0", Message::Digit('0')).wide(),
                Key::number(".", Message::Dot),
                Key::equals("=", Message::Equals),
            ]),
        ]
        .spacing(GAP);

        container(
            column![display, container(pad).center_x(Fill)]
                .spacing(12)
                .padding(iced::Padding {
                    top: 16.0,
                    right: 16.0,
                    bottom: 44.0,
                    left: 16.0,
                })
                .width(Fill),
        )
        .width(Fill)
        .height(Fill)
        .align_y(Alignment::End)
        .into()
    }
}

fn key_row(keys: Vec<Key>) -> Element<'static, Message> {
    keys.into_iter()
        .fold(row![].spacing(GAP), |row, key| row.push(key.into_element()))
        .into()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Number,
    Function,
    Operator,
    Equals,
}

struct Key {
    label: &'static str,
    message: Message,
    kind: Kind,
    wide: bool,
}

impl Key {
    fn number(label: &'static str, message: Message) -> Self {
        Self {
            label,
            message,
            kind: Kind::Number,
            wide: false,
        }
    }

    fn function(label: &'static str, message: Message) -> Self {
        Self {
            label,
            message,
            kind: Kind::Function,
            wide: false,
        }
    }

    fn operator(label: &'static str, message: Message) -> Self {
        Self {
            label,
            message,
            kind: Kind::Operator,
            wide: false,
        }
    }

    fn equals(label: &'static str, message: Message) -> Self {
        Self {
            label,
            message,
            kind: Kind::Equals,
            wide: false,
        }
    }

    fn wide(mut self) -> Self {
        self.wide = true;
        self
    }

    fn into_element(self) -> Element<'static, Message> {
        let (background, foreground, size) = match self.kind {
            Kind::Number => (NUMBER_KEY, DISPLAY, 30),
            Kind::Function => (FUNCTION_KEY, ACCENT, 22),
            Kind::Operator | Kind::Equals => (ACCENT, ON_ACCENT, 30),
        };

        let label = text(self.label)
            .size(size)
            .color(foreground)
            .width(Fill)
            .align_x(Center);

        button(
            container(label)
                .width(Fill)
                .height(Fill)
                .center_x(Fill)
                .center_y(Fill),
        )
        .on_press(self.message)
        .padding(0)
        .width(Length::Fixed(if self.wide { KEY * 2.0 + GAP } else { KEY }))
        .height(Length::Fixed(KEY))
        .style(move |_, status| {
            let pressed = matches!(
                status,
                button::Status::Pressed | button::Status::Hovered
            );

            button::Style {
                background: Some(
                    shift(background, if pressed { 0.07 } else { 0.0 }).into(),
                ),
                text_color: foreground,
                border: Border {
                    radius: Radius::from(999),
                    ..Border::default()
                },
                shadow: Shadow::default(),
                snap: false,
            }
        })
        .into()
    }
}

/// Lightens a colour so a pressed key reads as a separate state.
fn shift(color: Color, amount: f32) -> Color {
    Color {
        r: (color.r + amount).clamp(0.0, 1.0),
        g: (color.g + amount).clamp(0.0, 1.0),
        b: (color.b + amount).clamp(0.0, 1.0),
        a: color.a,
    }
}

/// Formats a result the way a calculator shows it: no trailing zeros and no
/// scientific notation for ordinary numbers.
fn format_value(value: f64) -> String {
    if !value.is_finite() {
        return String::from("Error");
    }

    if value.fract() == 0.0 && value.abs() < 1e12 {
        return format!("{value:.0}");
    }

    let mut formatted = format!("{value:.8}");

    while formatted.ends_with('0') {
        let _ = formatted.pop();
    }

    if formatted.ends_with('.') {
        let _ = formatted.pop();
    }

    formatted
}

#[derive(Debug, Clone, Copy)]
enum Message {
    Digit(char),
    Dot,
    Clear,
    Delete,
    Negate,
    Operator(Operator),
    Equals,
}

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

    iced::android::set_app(app);

    if let Err(error) = run() {
        log::error!("iced failed to start: {error}");
    }
}
