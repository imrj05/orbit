//! Sliding digits for already formatted UI values. Layout always measures the
//! destination string. Only changing digits need separate paint work.
use super::transition::Transition;
use crate::theme::{tokens::Motion, Theme};
use gpui::{
    point, App, Bounds, ContentMask, GlobalElementId, Pixels, ShapedLine, SharedString, TextAlign,
    Window,
};
use std::time::{Duration, Instant};

#[derive(Default)]
struct Counter {
    text: SharedString,
    // Units first, so a carry doesn't shift the existing wheels.
    wheels: Vec<Transition>,
}

impl Counter {
    fn update(&mut self, text: &SharedString, duration: Duration, now: Instant) -> bool {
        if duration.is_zero() {
            self.text = text.clone();
            self.wheels.clear();
            return false;
        }
        if self.text != *text {
            // Static rows retain just their formatted value. Allocate wheels
            // only once a mounted readout actually changes.
            if self.wheels.is_empty() {
                if self.text.is_empty() {
                    self.text = text.clone();
                    return false;
                }
                self.wheels
                    .extend(
                        self.text
                            .bytes()
                            .rev()
                            .filter(u8::is_ascii_digit)
                            .map(|byte| {
                                Transition::settled((byte - b'0') as f32, now)
                                    .easing(Motion::Interaction.easing())
                            }),
                    );
            }
            let mut len = 0;
            for byte in text.bytes().rev().filter(u8::is_ascii_digit) {
                let target = (byte - b'0') as f32;
                if let Some(wheel) = self.wheels.get_mut(len) {
                    // Take the short path through 9 ↔ 0. Redirect an interrupted
                    // wheel from its visible position, even mid-drag.
                    let current = wheel.value_at(now);
                    let nearest = target + ((current - target) / 10.).round() * 10.;
                    if wheel.to() != nearest {
                        wheel.retarget(nearest, duration, now);
                    }
                } else {
                    self.wheels.push(
                        Transition::settled(target, now).easing(Motion::Interaction.easing()),
                    );
                }
                len += 1;
            }
            self.wheels.truncate(len);
            self.text = text.clone();
        }
        let active = self.wheels.iter().any(|w| !w.is_done(now));
        if !active {
            self.wheels.clear();
        }
        active
    }
}

// Match GPUI's vertically centered baseline. Leading belongs to the row,
// not to the distance between two consecutive numbers.
fn digit_band(height: Pixels, ascent: Pixels, descent: Pixels, cap: Pixels) -> (Pixels, Pixels) {
    let baseline = (height - ascent - descent) / 2. + ascent;
    let travel = cap.ceil().min(height);
    ((baseline - travel).round(), travel)
}

/// GPUI drops the state with its element, including virtual rows leaving view.
pub(crate) fn paint(
    id: &GlobalElementId,
    line: &ShapedLine,
    bounds: Bounds<Pixels>,
    window: &mut Window,
    cx: &mut App,
) {
    let duration = cx
        .try_global::<Theme>()
        .map(|theme| Motion::Interaction.duration(theme))
        .unwrap_or_default();
    let now = Instant::now();
    let style = window.text_style();
    let height = window.line_height();
    window.with_element_state(id, |previous: Option<Counter>, window| {
        let mut state = previous.unwrap_or_default();
        if !state.update(&line.text, duration, now) {
            line.paint(
                bounds.origin,
                height,
                style.text_align,
                Some(bounds.size.width),
                window,
                cx,
            )
            .ok();
            return ((), state);
        }
        window.request_animation_frame();
        let slack = bounds.size.width - line.width;
        let left = bounds.origin.x
            + match style.text_align {
                TextAlign::Center => slack * 0.5,
                TextAlign::Right => slack,
                TextAlign::Left => gpui::px(0.),
            };
        let size = style.font_size.to_pixels(window.rem_size());
        // Split the shaped line so unchanged runs keep their original ink
        // (including the working indicator's moving highlight).
        let mut cursor = line.cursor();
        let system = window.text_system().clone();
        let cap = system.cap_height(system.resolve_font(&style.font()), size);
        let (top, travel) = digit_band(
            height,
            line.ascent,
            line.descent,
            if cap > gpui::px(0.) { cap } else { size },
        );
        let mut band = bounds;
        band.origin.y += top;
        band.size.height = travel;
        let mut draw = |fragment: &ShapedLine, x, offset: Option<f32>| {
            let mask = offset.map(|_| ContentMask { bounds: band });
            let origin = point(
                left + x,
                bounds.origin.y + travel * offset.unwrap_or_default(),
            );
            window.with_content_mask(mask, |window| {
                fragment
                    .paint(origin, height, TextAlign::Left, None, window, cx)
                    .ok();
            });
        };
        let digit_line =
            |digit: u8| system.shape_line(digit.to_string().into(), size, &[style.to_run(1)], None);
        let mut start = 0;
        for ((index, _), wheel) in line
            .text
            .match_indices(|c: char| c.is_ascii_digit())
            .zip(state.wheels.iter().rev())
        {
            if wheel.is_done(now) {
                continue;
            }
            if index > start {
                let x = cursor.x_offset();
                draw(&cursor.take_until(index), x, None);
            }
            let x = cursor.x_offset();
            start = index + 1;
            cursor.take_until(start);
            let position = wheel.value_at(now).rem_euclid(10.);
            let digit = position.floor() as u8 % 10;
            draw(&digit_line(digit), x, Some(-position.fract()));
            draw(
                &digit_line((digit + 1) % 10),
                x,
                Some(1. - position.fract()),
            );
        }
        if start < line.len() {
            let x = cursor.x_offset();
            draw(&cursor.take_until(line.len()), x, None);
        }
        ((), state)
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extra_line_spacing_moves_the_band_without_lengthening_the_roll() {
        use gpui::px;
        let band = |height| digit_band(px(height), px(12.), px(4.), px(9.8));
        assert_eq!(band(16.), (px(2.), px(10.)));
        assert_eq!(band(24.), (px(6.), px(10.)));
    }

    #[test]
    fn carry_and_reversal_resume_at_the_visible_digit() {
        let mut counter = Counter::default();
        let now = Instant::now();
        let duration = Duration::from_secs(1);
        assert!(!counter.update(&"$9.99".into(), duration, now));
        assert!(counter.update(&"$10.00".into(), duration, now));
        assert_eq!(counter.wheels[0].to(), 10.);
        let mid = now + duration / 2;
        let visible = counter.wheels[0].value_at(mid);
        assert!(counter.update(&"$9.99".into(), duration, mid));
        assert_eq!(counter.wheels[0].value_at(mid), visible);
        assert_eq!(counter.wheels.len(), 3);
        assert!(!counter.update(&"$9.99".into(), duration, mid + duration));
    }

    #[test]
    fn unchanged_places_and_format_only_edits_stay_still() {
        let mut counter = Counter::default();
        let now = Instant::now();
        let duration = Duration::from_secs(1);
        assert!(!counter.update(&"1,200".into(), duration, now));
        assert!(counter.wheels.is_empty());
        assert!(!counter.update(&"1 200 tokens".into(), duration, now));
        assert!(counter.update(&"1 201 tokens".into(), duration, now));
        assert_eq!(counter.wheels.iter().filter(|w| !w.is_done(now)).count(), 1);
        assert!(!counter.update(&"1 201 tokens".into(), duration, now + duration));
    }

    #[test]
    fn reduced_motion_finishes_an_active_roll() {
        let mut counter = Counter::default();
        let now = Instant::now();
        let duration = Duration::from_secs(1);
        counter.update(&"−12%".into(), duration, now);
        assert!(counter.update(&"−13%".into(), duration, now));
        assert!(!counter.update(&"−13%".into(), Duration::ZERO, now));
        assert!(!counter.update(&"−13%".into(), duration, now));
    }
}
