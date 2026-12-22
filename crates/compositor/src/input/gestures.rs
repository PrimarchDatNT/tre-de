//! Cử chỉ touchpad (vuốt, chụm, giữ) của libinput: chuyển cho app đang nhận con trỏ qua
//! `zwp_pointer_gestures_v1`. TRE không gán cử chỉ nào cho việc riêng, nên không giữ lại cái nào; lúc
//! khoá màn hình hay đang kéo cửa sổ, cử chỉ đi theo đúng chỗ con trỏ đang trỏ vào như chuột.

use smithay::backend::input::{
    Event, GestureBeginEvent, GestureEndEvent, GesturePinchUpdateEvent, GestureSwipeUpdateEvent, InputBackend, InputEvent,
};
use smithay::input::pointer::{
    GestureHoldBeginEvent, GestureHoldEndEvent, GesturePinchBeginEvent, GesturePinchEndEvent, GesturePinchUpdateEvent as PinchUpdate,
    GestureSwipeBeginEvent, GestureSwipeEndEvent, GestureSwipeUpdateEvent as SwipeUpdate,
};
use smithay::utils::{Serial, SERIAL_COUNTER};

use crate::state::Comp;

/// Sự kiện cử chỉ đã đổi sang kiểu của Smithay, sẵn sàng gửi cho con trỏ.
#[derive(Debug)]
pub(crate) enum Gesture {
    SwipeBegin(GestureSwipeBeginEvent),
    SwipeUpdate(SwipeUpdate),
    SwipeEnd(GestureSwipeEndEvent),
    PinchBegin(GesturePinchBeginEvent),
    PinchUpdate(PinchUpdate),
    PinchEnd(GesturePinchEndEvent),
    HoldBegin(GestureHoldBeginEvent),
    HoldEnd(GestureHoldEndEvent),
}

impl Gesture {
    /// Đổi sự kiện nhập sang cử chỉ; `None` nếu không phải cử chỉ. Lần bắt đầu và kết thúc mang số
    /// serial lấy từ `serial` (lần cập nhật không có).
    pub(crate) fn from_event<I: InputBackend>(event: &InputEvent<I>, mut serial: impl FnMut() -> Serial) -> Option<Self> {
        Some(match event {
            InputEvent::GestureSwipeBegin { event: e } => {
                Self::SwipeBegin(GestureSwipeBeginEvent { serial: serial(), time: e.time_msec(), fingers: e.fingers() })
            }
            InputEvent::GestureSwipeUpdate { event: e } => Self::SwipeUpdate(SwipeUpdate { time: e.time_msec(), delta: e.delta() }),
            InputEvent::GestureSwipeEnd { event: e } => {
                Self::SwipeEnd(GestureSwipeEndEvent { serial: serial(), time: e.time_msec(), cancelled: e.cancelled() })
            }
            InputEvent::GesturePinchBegin { event: e } => {
                Self::PinchBegin(GesturePinchBeginEvent { serial: serial(), time: e.time_msec(), fingers: e.fingers() })
            }
            InputEvent::GesturePinchUpdate { event: e } => {
                Self::PinchUpdate(PinchUpdate { time: e.time_msec(), delta: e.delta(), scale: e.scale(), rotation: e.rotation() })
            }
            InputEvent::GesturePinchEnd { event: e } => {
                Self::PinchEnd(GesturePinchEndEvent { serial: serial(), time: e.time_msec(), cancelled: e.cancelled() })
            }
            InputEvent::GestureHoldBegin { event: e } => {
                Self::HoldBegin(GestureHoldBeginEvent { serial: serial(), time: e.time_msec(), fingers: e.fingers() })
            }
            InputEvent::GestureHoldEnd { event: e } => {
                Self::HoldEnd(GestureHoldEndEvent { serial: serial(), time: e.time_msec(), cancelled: e.cancelled() })
            }
            _ => return None,
        })
    }
}

impl Gesture {
    /// Thời điểm của lần bắt đầu cử chỉ (ms), `None` nếu không phải lần bắt đầu.
    fn begin_time(&self) -> Option<u32> {
        match self {
            Self::SwipeBegin(e) => Some(e.time),
            Self::PinchBegin(e) => Some(e.time),
            Self::HoldBegin(e) => Some(e.time),
            _ => None,
        }
    }

    /// Cử chỉ này bắt đầu lúc giữ Super thì là một tổ hợp, như nút chuột, cuộn: thả Super không mở menu ứng
    /// dụng. Giữ ngón (`HoldBegin`) thì không: libinput gửi nó cả khi ngón tay chỉ đặt yên trên touchpad.
    fn combines_with_super(&self) -> bool {
        matches!(self, Self::SwipeBegin(_) | Self::PinchBegin(_))
    }
}

/// Cử chỉ đang bị bỏ (không gửi cho app) vì nó vừa bật màn hình.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) enum Swallow {
    #[default]
    No,
    /// Bỏ tới lần kết thúc.
    UntilEnd,
    /// Lần giữ ngón đang bị bỏ vừa kết thúc vì bị huỷ lúc (ms) này: libinput đổi nó sang vuốt / chụm
    /// thì lần bắt đầu kia tới ngay (`HOLD_HANDOFF_MS`), vẫn cùng lần chạm nên vẫn bỏ.
    AfterHold(u32),
}

/// Lần bắt đầu tới trong chừng này ms sau lần giữ ngón bị huỷ là cùng một lần chạm (libinput gửi cả
/// hai trong cùng một khung sự kiện). Muộn hơn (giữ ngón bị huỷ vì rê chuột, chạm) là cử chỉ mới.
const HOLD_HANDOFF_MS: u32 = 50;

/// Có gửi bước này của cử chỉ cho app không. Cử chỉ mà lần bắt đầu vừa bật màn hình (`woke`) bị bỏ cả
/// tới lần kết thúc, như phím đánh thức màn hình (`Action::Wake`): vuốt cho sáng màn hình không làm
/// trình duyệt lùi trang.
fn passes(swallow: &mut Swallow, woke: bool, gesture: &Gesture) -> bool {
    if let Some(time) = gesture.begin_time() {
        let same_touch = match *swallow {
            Swallow::No => false,
            Swallow::UntilEnd => true,
            Swallow::AfterHold(at) => time.wrapping_sub(at) <= HOLD_HANDOFF_MS,
        };
        *swallow = if woke || same_touch { Swallow::UntilEnd } else { Swallow::No };
        return *swallow == Swallow::No;
    }
    match gesture {
        Gesture::HoldEnd(e) if e.cancelled && *swallow != Swallow::No => {
            *swallow = Swallow::AfterHold(e.time);
            false
        }
        Gesture::SwipeEnd(_) | Gesture::PinchEnd(_) | Gesture::HoldEnd(_) => std::mem::take(swallow) == Swallow::No,
        _ => *swallow == Swallow::No,
    }
}

impl Comp {
    /// Nếu `event` là cử chỉ touchpad thì gửi cho con trỏ (bề mặt đang nhận con trỏ, hay thao tác kéo
    /// đang giữ con trỏ) và trả `true`. `woke`: chính sự kiện này vừa bật màn hình.
    pub(super) fn forward_gesture<I: InputBackend>(&mut self, event: &InputEvent<I>, woke: bool) -> bool {
        let Some(gesture) = Gesture::from_event(event, || SERIAL_COUNTER.next_serial()) else { return false };
        if gesture.combines_with_super() {
            self.super_alone = false;
        }
        if !passes(&mut self.swallow_gesture, woke, &gesture) {
            return true;
        }
        let Some(pointer) = self.seat.get_pointer() else { return true };
        match gesture {
            Gesture::SwipeBegin(e) => pointer.gesture_swipe_begin(self, &e),
            Gesture::SwipeUpdate(e) => pointer.gesture_swipe_update(self, &e),
            Gesture::SwipeEnd(e) => pointer.gesture_swipe_end(self, &e),
            Gesture::PinchBegin(e) => pointer.gesture_pinch_begin(self, &e),
            Gesture::PinchUpdate(e) => pointer.gesture_pinch_update(self, &e),
            Gesture::PinchEnd(e) => pointer.gesture_pinch_end(self, &e),
            Gesture::HoldBegin(e) => pointer.gesture_hold_begin(self, &e),
            Gesture::HoldEnd(e) => pointer.gesture_hold_end(self, &e),
        }
        true
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use crate::backend::udev::input_thread::tests::gesture_events;

    #[test]
    fn a_gesture_that_wakes_the_screen_never_reaches_the_app() {
        let g: Vec<Gesture> = gesture_events().iter().map(|e| Gesture::from_event(e, || Serial::from(1)).expect("cử chỉ")).collect();
        // g: vuốt (bắt đầu lúc 1 ms, bước, kết thúc huỷ), chụm (bắt đầu, bước, kết thúc), giữ (bắt đầu,
        // kết thúc huỷ lúc 8 ms).
        let (swipe_begin, swipe_step, swipe_end) = (&g[0], &g[1], &g[2]);
        let (hold_begin, hold_cancelled) = (&g[6], &g[7]);
        let swipe_at = |time| Gesture::SwipeBegin(GestureSwipeBeginEvent { serial: Serial::from(1), time, fingers: 3 });
        let mut swallowed = Swallow::No;
        // Màn hình đang sáng: gửi hết.
        assert!([swipe_begin, swipe_step, swipe_end].iter().all(|e| passes(&mut swallowed, false, e)));
        // Vuốt bật màn hình: bỏ cả cử chỉ, cử chỉ sau gửi bình thường.
        assert!(!passes(&mut swallowed, true, swipe_begin));
        assert!(!passes(&mut swallowed, false, swipe_step));
        assert!(!passes(&mut swallowed, false, swipe_end));
        assert!(passes(&mut swallowed, false, swipe_begin));
        assert!(passes(&mut swallowed, false, swipe_end));
        // Giữ ngón bật màn hình rồi libinput đổi sang vuốt (giữ kết thúc vì bị huỷ, vuốt bắt đầu ngay):
        // vẫn bỏ tới hết vuốt.
        assert!(!passes(&mut swallowed, true, hold_begin));
        assert!(!passes(&mut swallowed, false, hold_cancelled));
        assert!(!passes(&mut swallowed, false, &swipe_at(8)));
        assert!(!passes(&mut swallowed, false, swipe_end));
        assert!(passes(&mut swallowed, false, hold_begin));
        assert!(passes(&mut swallowed, false, hold_cancelled), "giữ ngón bị huỷ lúc không bỏ gì thì vẫn gửi");
        // Giữ ngón bật màn hình rồi bị huỷ vì rê chuột: cử chỉ sau đó (lâu sau) là cử chỉ mới, gửi bình thường.
        assert!(!passes(&mut swallowed, true, hold_begin));
        assert!(!passes(&mut swallowed, false, hold_cancelled));
        assert!(passes(&mut swallowed, false, &swipe_at(8 + 60_000)));
        assert!(passes(&mut swallowed, false, swipe_end));
    }

    #[test]
    fn only_a_swipe_or_pinch_makes_super_a_combination() {
        let combines: Vec<bool> = gesture_events()
            .iter()
            .map(|e| Gesture::from_event(e, || Serial::from(1)).expect("cử chỉ").combines_with_super())
            .collect();
        // Vuốt (bắt đầu, bước, kết thúc), chụm (như trên), giữ (bắt đầu, kết thúc): ngón tay đặt yên không tính.
        assert_eq!(combines, [true, false, false, true, false, false, false, false]);
    }

    #[test]
    fn every_gesture_event_reaches_the_pointer_with_all_fields() {
        let mut next = 0u32;
        let mut serial = || {
            next += 1;
            Serial::from(next)
        };
        let g: Vec<Gesture> = gesture_events().iter().map(|e| Gesture::from_event(e, &mut serial).expect("cử chỉ")).collect();
        // Serial chỉ cấp cho lần bắt đầu / kết thúc (6 lần), theo thứ tự sự kiện; thời gian ra ms.
        let Gesture::SwipeBegin(e) = &g[0] else { panic!("{:?}", g[0]) };
        assert_eq!((u32::from(e.serial), e.time, e.fingers), (1, 1, 3));
        let Gesture::SwipeUpdate(e) = &g[1] else { panic!("{:?}", g[1]) };
        assert_eq!((e.time, e.delta), (2, (1.5, -2.5).into()));
        let Gesture::SwipeEnd(e) = &g[2] else { panic!("{:?}", g[2]) };
        assert_eq!((u32::from(e.serial), e.time, e.cancelled), (2, 3, true));
        let Gesture::PinchBegin(e) = &g[3] else { panic!("{:?}", g[3]) };
        assert_eq!((u32::from(e.serial), e.time, e.fingers), (3, 4, 2));
        let Gesture::PinchUpdate(e) = &g[4] else { panic!("{:?}", g[4]) };
        assert_eq!((e.time, e.delta, e.scale, e.rotation), (5, (0.25, 0.75).into(), 1.25, -30.0));
        let Gesture::PinchEnd(e) = &g[5] else { panic!("{:?}", g[5]) };
        assert_eq!((u32::from(e.serial), e.time, e.cancelled), (4, 6, false));
        let Gesture::HoldBegin(e) = &g[6] else { panic!("{:?}", g[6]) };
        assert_eq!((u32::from(e.serial), e.time, e.fingers), (5, 7, 4));
        let Gesture::HoldEnd(e) = &g[7] else { panic!("{:?}", g[7]) };
        assert_eq!((u32::from(e.serial), e.time, e.cancelled), (6, 8, true));
    }

    #[test]
    fn other_input_is_not_a_gesture() {
        let other: InputEvent<crate::backend::udev::input_thread::ThreadInput> = InputEvent::Special(());
        assert!(Gesture::from_event(&other, || unreachable!()).is_none());
    }
}
