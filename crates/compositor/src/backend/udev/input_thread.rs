#![cfg(target_os = "linux")]
//! Luồng `tre:input`: đọc bàn phím, chuột, touchpad (libinput) trên luồng riêng rồi gửi cho luồng
//! chính, luồng chính xử lý như trước (`Comp::process_input_event`).
//!
//! Lý do: luồng chính có lúc kẹt hàng trăm ms tới 2 s trong lệnh gửi GPU, chờ khoá buffer mà app khác
//! giữ trong lúc app đó nạp lại buffer của nó từ swap (`tools/stress-desktop-2026-12-15.md`). Khi đó
//! sự kiện vẫn được đọc và xếp hàng, còn con trỏ thì luồng này tự dời trên mặt phẳng con trỏ của KMS
//! (`move_cursor`), theo đúng công thức luồng chính sẽ tính (`clamp_to_rects`), nên chuột vẫn chạy dù
//! nội dung màn hình đứng. Luồng chính chạy bình thường thì luồng này không đụng tới con trỏ.
//!
//! Libseat chỉ dùng được trên luồng chính: libinput mở / đóng thiết bị thì nhờ luồng chính (`Request`).
//!
//! shortcut: khung luồng chính đang vẽ lúc kẹt mang chỗ con trỏ lúc bắt đầu vẽ. Chuột đang di khi kẹt
//! bắt đầu thì khung đó đưa con trỏ lùi về chỗ cũ trong một nhịp màn hình rồi khung sau mới tới chỗ
//! mới; chuột đứng yên lúc đó thì Smithay không đụng tới mặt phẳng con trỏ và không có bước lùi. Cần
//! hơn thì phải sửa chỗ con trỏ trong khung đã vẽ trước khi đưa lên (Smithay chưa cho).

use std::collections::{HashMap, VecDeque};
use std::hash::{Hash, Hasher};
use std::os::fd::OwnedFd;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, mpsc};
use std::time::{Duration, Instant};

use smithay::backend::drm::DrmDeviceFd;
use smithay::backend::input::{
    AbsolutePositionEvent, Axis, AxisRelativeDirection, AxisSource, ButtonState, Device, DeviceCapability, Event,
    GestureBeginEvent, GestureEndEvent, GestureHoldBeginEvent, GestureHoldEndEvent, GesturePinchBeginEvent,
    GesturePinchEndEvent, GesturePinchUpdateEvent, GestureSwipeBeginEvent, GestureSwipeEndEvent, GestureSwipeUpdateEvent,
    InputBackend, InputEvent, KeyState, KeyboardKeyEvent, Keycode, PointerAxisEvent, PointerButtonEvent, PointerMotionAbsoluteEvent,
    PointerMotionEvent, Switch, SwitchState, SwitchToggleEvent, TouchDownEvent, TouchEvent, TouchSlot, UnusedEvent,
};
use smithay::backend::libinput::LibinputInputBackend;
use smithay::reexports::calloop::{EventLoop, LoopHandle, channel};
use smithay::reexports::drm::control::{Device as _, crtc};
use smithay::reexports::input::{self as libinput, Libinput, LibinputInterface};
use smithay::utils::{Logical, Physical, Point};

use crate::state::desks::Rectangle32;
use crate::state::geometry::clamp_to_rects;

/// Lần chuột di chưa được luồng chính xử lý lâu hơn mức này thì coi là luồng chính đang kẹt. Dài hơn
/// một nhịp 60 Hz: khung vẽ hơi lâu hay một loạt việc dài của luồng chính không làm luồng này dời con
/// trỏ lên trước rồi khung đó kéo nó lùi lại; chỉ lần kẹt thật (lỡ nhịp) mới tính.
const STALL: Duration = Duration::from_millis(30);
/// Ghi log lần kẹt có dời con trỏ (hay lỗi dời) nhiều nhất một dòng mỗi chừng này.
const LOG_EVERY: Duration = Duration::from_secs(5);

// ---------------------------------------------------------------------------------------------
// Sự kiện gửi sang luồng chính. Sự kiện libinput gắn với context của luồng này nên không gửi qua
// luồng được: chép thành dữ liệu thường, cài các trait sự kiện của Smithay cho chúng.

/// Backend nhập của luồng chính khi libinput chạy ở luồng `tre:input`.
#[derive(Debug)]
pub struct ThreadInput;

/// Thiết bị nhập (bản chép, so sánh theo tên hệ thống như libinput).
#[derive(Debug, Clone)]
pub struct InputDevice(Arc<DeviceInfo>);

#[derive(Debug)]
struct DeviceInfo {
    id: String,
    name: String,
    caps: u8,
}

const CAPS: [DeviceCapability; 7] = [
    DeviceCapability::Keyboard,
    DeviceCapability::Pointer,
    DeviceCapability::Touch,
    DeviceCapability::TabletTool,
    DeviceCapability::TabletPad,
    DeviceCapability::Gesture,
    DeviceCapability::Switch,
];

impl PartialEq for InputDevice {
    fn eq(&self, other: &Self) -> bool {
        self.0.id == other.0.id
    }
}
impl Eq for InputDevice {}
impl Hash for InputDevice {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.0.id.hash(state);
    }
}

impl Device for InputDevice {
    fn id(&self) -> String {
        self.0.id.clone()
    }
    fn name(&self) -> String {
        self.0.name.clone()
    }
    fn has_capability(&self, capability: DeviceCapability) -> bool {
        CAPS.iter().position(|c| *c == capability).is_some_and(|i| self.0.caps & (1 << i) != 0)
    }
    fn usb_id(&self) -> Option<(u32, u32)> {
        None
    }
    fn syspath(&self) -> Option<PathBuf> {
        None
    }
}

/// Một sự kiện đã chép: thời điểm (µs), thiết bị, dữ liệu riêng của loại sự kiện.
#[derive(Debug)]
pub struct Ev<T> {
    time: u64,
    device: InputDevice,
    data: T,
}

impl<T> Event<ThreadInput> for Ev<T> {
    fn time(&self) -> u64 {
        self.time
    }
    fn device(&self) -> InputDevice {
        self.device.clone()
    }
}

#[derive(Debug)]
pub struct Key {
    code: Keycode,
    state: KeyState,
    count: u32,
}
impl KeyboardKeyEvent<ThreadInput> for Ev<Key> {
    fn key_code(&self) -> Keycode {
        self.data.code
    }
    fn state(&self) -> KeyState {
        self.data.state
    }
    fn count(&self) -> u32 {
        self.data.count
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Motion {
    dx: f64,
    dy: f64,
    ux: f64,
    uy: f64,
}
impl PointerMotionEvent<ThreadInput> for Ev<Motion> {
    fn delta_x(&self) -> f64 {
        self.data.dx
    }
    fn delta_y(&self) -> f64 {
        self.data.dy
    }
    fn delta_x_unaccel(&self) -> f64 {
        self.data.ux
    }
    fn delta_y_unaccel(&self) -> f64 {
        self.data.uy
    }
}

/// Vị trí tuyệt đối theo tỉ lệ trên vùng của thiết bị (0..1): `x_transformed(w)` là `x * w`.
#[derive(Debug, Clone, Copy)]
pub struct Abs {
    x: f64,
    y: f64,
}
impl AbsolutePositionEvent<ThreadInput> for Ev<Abs> {
    fn x(&self) -> f64 {
        self.data.x
    }
    fn y(&self) -> f64 {
        self.data.y
    }
    fn x_transformed(&self, width: i32) -> f64 {
        self.data.x * width as f64
    }
    fn y_transformed(&self, height: i32) -> f64 {
        self.data.y * height as f64
    }
}
impl PointerMotionAbsoluteEvent<ThreadInput> for Ev<Abs> {}

#[derive(Debug)]
pub struct Button {
    code: u32,
    state: ButtonState,
}
impl PointerButtonEvent<ThreadInput> for Ev<Button> {
    fn button_code(&self) -> u32 {
        self.data.code
    }
    fn state(&self) -> ButtonState {
        self.data.state
    }
}

/// Lăn: giá trị của trục ngang, trục dọc (theo thứ tự `AXES`).
#[derive(Debug)]
pub struct Scroll {
    source: AxisSource,
    amount: [Option<f64>; 2],
    v120: [Option<f64>; 2],
    direction: [AxisRelativeDirection; 2],
}
const AXES: [Axis; 2] = [Axis::Horizontal, Axis::Vertical];
fn axis_index(axis: Axis) -> usize {
    match axis {
        Axis::Horizontal => 0,
        Axis::Vertical => 1,
    }
}
impl PointerAxisEvent<ThreadInput> for Ev<Scroll> {
    fn amount(&self, axis: Axis) -> Option<f64> {
        self.data.amount[axis_index(axis)]
    }
    fn amount_v120(&self, axis: Axis) -> Option<f64> {
        self.data.v120[axis_index(axis)]
    }
    fn source(&self) -> AxisSource {
        self.data.source
    }
    fn relative_direction(&self, axis: Axis) -> AxisRelativeDirection {
        self.data.direction[axis_index(axis)]
    }
}

#[derive(Debug)]
pub struct Toggle {
    switch: Option<Switch>,
    state: SwitchState,
}
impl SwitchToggleEvent<ThreadInput> for Ev<Toggle> {
    fn switch(&self) -> Option<Switch> {
        self.data.switch
    }
    fn state(&self) -> SwitchState {
        self.data.state
    }
}

/// Chạm màn hình (chỉ lần chạm đầu: luồng chính dùng nó để bật màn hình).
#[derive(Debug)]
pub struct Touch {
    slot: TouchSlot,
    at: Abs,
}
impl TouchEvent<ThreadInput> for Ev<Touch> {
    fn slot(&self) -> TouchSlot {
        self.data.slot
    }
}
impl AbsolutePositionEvent<ThreadInput> for Ev<Touch> {
    fn x(&self) -> f64 {
        self.data.at.x
    }
    fn y(&self) -> f64 {
        self.data.at.y
    }
    fn x_transformed(&self, width: i32) -> f64 {
        self.data.at.x * width as f64
    }
    fn y_transformed(&self, height: i32) -> f64 {
        self.data.at.y * height as f64
    }
}
impl TouchDownEvent<ThreadInput> for Ev<Touch> {}

/// Bắt đầu cử chỉ touchpad (vuốt, chụm, giữ): số ngón.
#[derive(Debug)]
pub struct Gesture {
    fingers: u32,
}
impl Gesture {
    fn copy<E: GestureBeginEvent<B>, B: InputBackend>(e: &E) -> Self {
        Self { fingers: e.fingers() }
    }
}
impl GestureBeginEvent<ThreadInput> for Ev<Gesture> {
    fn fingers(&self) -> u32 {
        self.data.fingers
    }
}
impl GestureSwipeBeginEvent<ThreadInput> for Ev<Gesture> {}
impl GesturePinchBeginEvent<ThreadInput> for Ev<Gesture> {}
impl GestureHoldBeginEvent<ThreadInput> for Ev<Gesture> {}

/// Vuốt đang diễn ra: độ dời tâm các ngón so với lần trước.
#[derive(Debug)]
pub struct SwipeStep {
    dx: f64,
    dy: f64,
}
impl SwipeStep {
    /// Chép từ sự kiện của backend `B` (libinput lúc chạy, `ThreadInput` trong test).
    fn copy<B: InputBackend>(e: &B::GestureSwipeUpdateEvent) -> Self {
        Self { dx: e.delta_x(), dy: e.delta_y() }
    }
}
impl GestureSwipeUpdateEvent<ThreadInput> for Ev<SwipeStep> {
    fn delta_x(&self) -> f64 {
        self.data.dx
    }
    fn delta_y(&self) -> f64 {
        self.data.dy
    }
}

/// Chụm đang diễn ra: độ dời tâm, tỉ lệ so với lúc bắt đầu, góc xoay (độ) so với lần trước.
#[derive(Debug)]
pub struct PinchStep {
    dx: f64,
    dy: f64,
    scale: f64,
    rotation: f64,
}
impl PinchStep {
    fn copy<B: InputBackend>(e: &B::GesturePinchUpdateEvent) -> Self {
        Self { dx: e.delta_x(), dy: e.delta_y(), scale: e.scale(), rotation: e.rotation() }
    }
}
impl GesturePinchUpdateEvent<ThreadInput> for Ev<PinchStep> {
    fn delta_x(&self) -> f64 {
        self.data.dx
    }
    fn delta_y(&self) -> f64 {
        self.data.dy
    }
    fn scale(&self) -> f64 {
        self.data.scale
    }
    fn rotation(&self) -> f64 {
        self.data.rotation
    }
}

/// Kết thúc cử chỉ (vuốt, chụm, giữ): `cancelled` khi libinput huỷ giữa chừng.
#[derive(Debug)]
pub struct GestureEnd {
    cancelled: bool,
}
impl GestureEnd {
    fn copy<E: GestureEndEvent<B>, B: InputBackend>(e: &E) -> Self {
        Self { cancelled: e.cancelled() }
    }
}
impl GestureEndEvent<ThreadInput> for Ev<GestureEnd> {
    fn cancelled(&self) -> bool {
        self.data.cancelled
    }
}
impl GestureSwipeEndEvent<ThreadInput> for Ev<GestureEnd> {}
impl GesturePinchEndEvent<ThreadInput> for Ev<GestureEnd> {}
impl GestureHoldEndEvent<ThreadInput> for Ev<GestureEnd> {}

impl InputBackend for ThreadInput {
    type Device = InputDevice;
    type KeyboardKeyEvent = Ev<Key>;
    type PointerAxisEvent = Ev<Scroll>;
    type PointerButtonEvent = Ev<Button>;
    type PointerMotionEvent = Ev<Motion>;
    type PointerMotionAbsoluteEvent = Ev<Abs>;
    type GestureSwipeBeginEvent = Ev<Gesture>;
    type GestureSwipeUpdateEvent = Ev<SwipeStep>;
    type GestureSwipeEndEvent = Ev<GestureEnd>;
    type GesturePinchBeginEvent = Ev<Gesture>;
    type GesturePinchUpdateEvent = Ev<PinchStep>;
    type GesturePinchEndEvent = Ev<GestureEnd>;
    type GestureHoldBeginEvent = Ev<Gesture>;
    type GestureHoldEndEvent = Ev<GestureEnd>;
    type TouchDownEvent = Ev<Touch>;
    type TouchUpEvent = UnusedEvent;
    type TouchMotionEvent = UnusedEvent;
    type TouchCancelEvent = UnusedEvent;
    type TouchFrameEvent = UnusedEvent;
    type TabletToolAxisEvent = UnusedEvent;
    type TabletToolProximityEvent = UnusedEvent;
    type TabletToolTipEvent = UnusedEvent;
    type TabletToolButtonEvent = UnusedEvent;
    type SwitchToggleEvent = Ev<Toggle>;
    /// Sự kiện luồng chính chỉ cần biết là có (`convert`).
    type SpecialEvent = ();
}

/// Thiết bị đã chép, theo tên hệ thống (mỗi sự kiện dùng lại bản chép, không chép chuỗi mỗi lần).
#[derive(Default)]
struct Devices(HashMap<String, InputDevice>);

impl Devices {
    fn get(&mut self, device: &libinput::Device) -> InputDevice {
        if let Some(d) = self.0.get(device.sysname()) {
            return d.clone();
        }
        let caps = CAPS.iter().enumerate().filter(|(_, c)| Device::has_capability(device, **c)).fold(0u8, |m, (i, _)| m | 1 << i);
        let d = InputDevice(Arc::new(DeviceInfo { id: device.sysname().to_owned(), name: device.name().to_owned(), caps }));
        self.0.insert(d.0.id.clone(), d.clone());
        d
    }
}

/// Chép sự kiện libinput thành sự kiện gửi được qua luồng. Sự kiện luồng chính không đọc (chạm ngoài
/// lần chạm đầu, bút vẽ, thêm / bớt thiết bị) thành `Special`: luồng chính vẫn tính là có
/// người dùng máy (không tự khoá giữa lúc vẽ bằng bút) như khi libinput chạy ở luồng chính.
fn convert(event: InputEvent<LibinputInputBackend>, devices: &mut Devices) -> InputEvent<ThreadInput> {
    fn ev<E: Event<LibinputInputBackend>, T>(e: &E, devices: &mut Devices, data: T) -> Ev<T> {
        Ev { time: e.time(), device: devices.get(&e.device()), data }
    }
    match event {
        InputEvent::Keyboard { event: e } => {
            let data = Key { code: e.key_code(), state: e.state(), count: e.count() };
            InputEvent::Keyboard { event: ev(&e, devices, data) }
        }
        InputEvent::PointerMotion { event: e } => {
            let data = Motion { dx: e.delta_x(), dy: e.delta_y(), ux: e.delta_x_unaccel(), uy: e.delta_y_unaccel() };
            InputEvent::PointerMotion { event: ev(&e, devices, data) }
        }
        InputEvent::PointerMotionAbsolute { event: e } => {
            let data = Abs { x: e.x_transformed(1), y: e.y_transformed(1) };
            InputEvent::PointerMotionAbsolute { event: ev(&e, devices, data) }
        }
        InputEvent::PointerButton { event: e } => {
            let data = Button { code: e.button_code(), state: e.state() };
            InputEvent::PointerButton { event: ev(&e, devices, data) }
        }
        InputEvent::PointerAxis { event: e } => {
            let data = Scroll {
                source: e.source(),
                amount: AXES.map(|a| e.amount(a)),
                v120: AXES.map(|a| e.amount_v120(a)),
                direction: AXES.map(|a| e.relative_direction(a)),
            };
            InputEvent::PointerAxis { event: ev(&e, devices, data) }
        }
        InputEvent::SwitchToggle { event: e } => {
            let data = Toggle { switch: SwitchToggleEvent::<LibinputInputBackend>::switch(&e), state: e.state() };
            InputEvent::SwitchToggle { event: ev(&e, devices, data) }
        }
        InputEvent::TouchDown { event: e } => {
            let data = Touch { slot: e.slot(), at: Abs { x: e.x_transformed(1), y: e.y_transformed(1) } };
            InputEvent::TouchDown { event: ev(&e, devices, data) }
        }
        InputEvent::GestureSwipeBegin { event: e } => {
            let data = Gesture::copy::<_, LibinputInputBackend>(&e);
            InputEvent::GestureSwipeBegin { event: ev(&e, devices, data) }
        }
        InputEvent::GestureSwipeUpdate { event: e } => {
            let data = SwipeStep::copy::<LibinputInputBackend>(&e);
            InputEvent::GestureSwipeUpdate { event: ev(&e, devices, data) }
        }
        InputEvent::GestureSwipeEnd { event: e } => {
            let data = GestureEnd::copy::<_, LibinputInputBackend>(&e);
            InputEvent::GestureSwipeEnd { event: ev(&e, devices, data) }
        }
        InputEvent::GesturePinchBegin { event: e } => {
            let data = Gesture::copy::<_, LibinputInputBackend>(&e);
            InputEvent::GesturePinchBegin { event: ev(&e, devices, data) }
        }
        InputEvent::GesturePinchUpdate { event: e } => {
            let data = PinchStep::copy::<LibinputInputBackend>(&e);
            InputEvent::GesturePinchUpdate { event: ev(&e, devices, data) }
        }
        InputEvent::GesturePinchEnd { event: e } => {
            let data = GestureEnd::copy::<_, LibinputInputBackend>(&e);
            InputEvent::GesturePinchEnd { event: ev(&e, devices, data) }
        }
        InputEvent::GestureHoldBegin { event: e } => {
            let data = Gesture::copy::<_, LibinputInputBackend>(&e);
            InputEvent::GestureHoldBegin { event: ev(&e, devices, data) }
        }
        InputEvent::GestureHoldEnd { event: e } => {
            let data = GestureEnd::copy::<_, LibinputInputBackend>(&e);
            InputEvent::GestureHoldEnd { event: ev(&e, devices, data) }
        }
        _ => InputEvent::Special(()),
    }
}

// ---------------------------------------------------------------------------------------------
// Con trỏ: luồng chính báo chỗ con trỏ, các màn hình, con trỏ nằm ở đâu trên mặt phẳng con trỏ;
// luồng input đoán chỗ mới khi luồng chính kẹt.

/// Con trỏ trên mặt phẳng con trỏ của một màn hình (khung vừa đưa lên): góc trên trái của mặt phẳng
/// cách điểm con trỏ (đã đổi sang pixel thật của màn hình) một đoạn `offset` (điểm nóng của hình).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Plane {
    pub(super) rect: Rectangle32,
    pub(super) scale: f64,
    pub(super) offset: Point<f64, Physical>,
}

impl Plane {
    /// Chỗ đặt mặt phẳng con trỏ khi con trỏ ở `pos`; `None` khi `pos` ra ngoài màn hình này.
    fn place(&self, pos: Point<f64, Logical>) -> Option<(i32, i32)> {
        if !self.rect.to_f64().contains(pos) {
            return None;
        }
        let local = (pos - self.rect.loc.to_f64()).to_physical(self.scale) + self.offset;
        Some((local.x.round() as i32, local.y.round() as i32))
    }
}

/// Một lần chuột di: độ dời (chuột, touchpad) hay vị trí tuyệt đối theo tỉ lệ (bút, máy ảo).
#[derive(Debug, Clone, Copy)]
enum Move {
    By(Point<f64, Logical>),
    To(Abs),
}

/// Chỗ con trỏ sau các lần di `moves` tính từ `base`, đúng như luồng chính tính
/// (`Comp::process_input_event`): độ dời thì cộng rồi giữ trong các màn hình, vị trí tuyệt đối thì
/// đặt trên màn hình chính `main`.
fn predict<'a>(base: Point<f64, Logical>, moves: impl Iterator<Item = &'a Move>, outputs: &[Rectangle32], main: Rectangle32) -> Point<f64, Logical> {
    moves.fold(base, |pos, m| match *m {
        Move::By(delta) => clamp_to_rects(pos + delta, outputs),
        Move::To(at) => Point::from((at.x * main.size.w as f64, at.y * main.size.h as f64)) + main.loc.to_f64(),
    })
}

#[derive(Default)]
struct Shared {
    /// Chỗ con trỏ của luồng chính, sau sự kiện thứ `seq` (và sau các lần đặt lại không qua sự kiện).
    pos: Point<f64, Logical>,
    seq: u64,
    /// Các màn hình đang bật, và màn hình chính (cho vị trí tuyệt đối).
    outputs: Vec<Rectangle32>,
    main: Rectangle32,
    planes: HashMap<crtc::Handle, Plane>,
}

/// Chung giữa luồng chính và luồng input.
pub(super) struct CursorShare {
    shared: Mutex<Shared>,
    /// Phiên đang hiện (đang ở TTY khác thì không được đụng tới KMS).
    active: AtomicBool,
}

impl CursorShare {
    pub(super) fn new() -> Self {
        Self { shared: Mutex::default(), active: AtomicBool::new(true) }
    }

    fn lock(&self) -> MutexGuard<'_, Shared> {
        self.shared.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Luồng chính xử lý xong sự kiện `seq`; con trỏ đang ở `pos`.
    pub(super) fn input_done(&self, seq: u64, pos: Point<f64, Logical>) {
        let mut s = self.lock();
        s.seq = seq;
        s.pos = pos;
    }

    /// Đầu mỗi lần vẽ (trước phần có thể kẹt): chỗ con trỏ (có thể vừa bị đặt lại không qua sự kiện
    /// nhập) và các màn hình. Bỏ mặt phẳng của màn hình không còn bật.
    pub(super) fn frame_start(&self, pos: Point<f64, Logical>, outputs: Vec<Rectangle32>, main: Rectangle32) {
        let mut s = self.lock();
        s.pos = pos;
        s.planes.retain(|_, p| outputs.contains(&p.rect));
        s.outputs = outputs;
        s.main = main;
    }

    /// Đã đưa khung của `crtc` lên: con trỏ nằm trên mặt phẳng con trỏ ở đâu (`None`: vẽ chung vào
    /// khung, luồng input không dời được).
    pub(super) fn frame_done(&self, crtc: crtc::Handle, plane: Option<Plane>) {
        let mut s = self.lock();
        match plane {
            Some(p) => s.planes.insert(crtc, p),
            None => s.planes.remove(&crtc),
        };
    }

    /// Màn hình tắt hết: không còn mặt phẳng con trỏ nào đang hiện.
    pub(super) fn forget_planes(&self) {
        self.lock().planes.clear();
    }

    pub(super) fn set_active(&self, active: bool) {
        self.active.store(active, Ordering::Relaxed);
    }
}

// ---------------------------------------------------------------------------------------------
// Luồng.

/// Luồng input nhờ luồng chính mở / đóng thiết bị qua phiên đăng nhập (libseat).
pub(super) enum Request {
    Open { path: PathBuf, flags: i32, reply: mpsc::SyncSender<Result<OwnedFd, i32>> },
    Close(OwnedFd),
}

/// Một sự kiện nhập gửi sang luồng chính, đánh số theo thứ tự.
pub(super) struct Input {
    pub(super) seq: u64,
    pub(super) event: InputEvent<ThreadInput>,
}

enum Command {
    Suspend,
    Resume,
}

struct Opener(channel::Sender<Request>);

impl LibinputInterface for Opener {
    fn open_restricted(&mut self, path: &Path, flags: i32) -> Result<OwnedFd, i32> {
        let (reply, answer) = mpsc::sync_channel(1);
        self.0.send(Request::Open { path: path.to_owned(), flags, reply }).map_err(|_| libc::EIO)?;
        answer.recv().unwrap_or(Err(libc::EIO))
    }

    fn close_restricted(&mut self, fd: OwnedFd) {
        let _ = self.0.send(Request::Close(fd));
    }
}

/// Điều khiển luồng input từ luồng chính.
pub(super) struct InputThread {
    commands: channel::Sender<Command>,
}

impl InputThread {
    /// Chạy luồng `tre:input` cho ghế `seat` ở lần lặp đầu của vòng sự kiện `handle`: libinput đọc
    /// biến môi trường (`getenv`), mà lúc dựng phiên luồng chính còn đặt biến môi trường, việc chỉ an
    /// toàn khi còn một luồng (`app::run`). Thiết bị được mở qua `requests`, sự kiện tới `events`.
    /// Luồng dừng vì bất cứ lý do gì (cả panic) thì `events` đóng (`Event::Closed`).
    pub(super) fn start<D>(
        handle: &LoopHandle<'static, D>,
        seat: String,
        requests: channel::Sender<Request>,
        events: channel::Sender<Input>,
        share: Arc<CursorShare>,
        drm: DrmDeviceFd,
    ) -> Self {
        let (commands, inbox) = channel::channel();
        handle.insert_idle(move |_| {
            let spawned = std::thread::Builder::new().name("tre:input".into()).spawn(move || run(seat, requests, events, share, drm, inbox));
            if let Err(e) = spawned {
                eprintln!("Không mở được luồng input: {e}");
            }
        });
        Self { commands }
    }

    /// Sang TTY khác: thả thiết bị nhập.
    pub(super) fn suspend(&self) {
        let _ = self.commands.send(Command::Suspend);
    }

    /// Quay lại: mở lại thiết bị nhập.
    pub(super) fn resume(&self) {
        let _ = self.commands.send(Command::Resume);
    }
}

/// Thân luồng `tre:input`: chỉ trả về khi có lỗi.
fn run(
    seat: String,
    requests: channel::Sender<Request>,
    events: channel::Sender<Input>,
    share: Arc<CursorShare>,
    drm: DrmDeviceFd,
    inbox: channel::Channel<Command>,
) {
    super::realtime::realtime("tre:input", super::realtime::INPUT);
    let mut libinput = Libinput::new_with_udev(Opener(requests));
    if libinput.udev_assign_seat(&seat).is_err() {
        eprintln!("libinput không gán được seat {seat}: không có bàn phím, chuột");
        return;
    }
    let mut event_loop: EventLoop<Worker> = match EventLoop::try_new() {
        Ok(l) => l,
        Err(e) => {
            eprintln!("Không tạo được vòng lặp của luồng input: {e}");
            return;
        }
    };
    let handle = event_loop.handle();
    let inserted = handle
        .insert_source(LibinputInputBackend::new(libinput.clone()), |event, _, w: &mut Worker| w.event(event))
        .map_err(|e| e.error.to_string())
        .and_then(|_| {
            handle
                .insert_source(inbox, |cmd, _, w: &mut Worker| match cmd {
                    channel::Event::Msg(Command::Suspend) => w.libinput.suspend(),
                    channel::Event::Msg(Command::Resume) => {
                        if w.libinput.resume().is_err() {
                            eprintln!("libinput không khôi phục được thiết bị nhập");
                        }
                    }
                    channel::Event::Closed => {}
                })
                .map_err(|e| e.error.to_string())
        });
    if let Err(e) = inserted {
        eprintln!("Luồng input không chạy được: {e}");
        return;
    }
    let mut worker = Worker { libinput, events, share, drm, devices: Devices::default(), cursor: Follow::default() };
    loop {
        if let Err(e) = event_loop.dispatch(None, &mut worker) {
            eprintln!("Luồng input dừng: {e}");
            return;
        }
    }
}

struct Worker {
    libinput: Libinput,
    events: channel::Sender<Input>,
    share: Arc<CursorShare>,
    drm: DrmDeviceFd,
    devices: Devices,
    cursor: Follow,
}

impl Worker {
    fn event(&mut self, event: InputEvent<LibinputInputBackend>) {
        if let InputEvent::DeviceRemoved { device } = &event {
            self.devices.0.remove(device.sysname());
        }
        let event = convert(event, &mut self.devices);
        let moved = match &event {
            InputEvent::PointerMotion { event } => Some(Move::By(event.delta())),
            InputEvent::PointerMotionAbsolute { event } => Some(Move::To(event.data)),
            _ => None,
        };
        let now = Instant::now();
        let seq = self.cursor.sent(now, moved);
        if moved.is_some() {
            self.cursor.follow(now, &self.share, &self.drm);
        }
        let _ = self.events.send(Input { seq, event });
    }
}

/// Lần chuột di đã gửi mà luồng chính chưa xử lý xong.
struct Pending {
    seq: u64,
    sent: Instant,
    moved: Move,
}

/// Theo con trỏ khi luồng chính kẹt.
#[derive(Default)]
struct Follow {
    seq: u64,
    pending: VecDeque<Pending>,
    /// Lần kẹt đang theo.
    stall: Option<Stall>,
    logged: Option<Instant>,
}

struct Stall {
    /// Sự kiện đầu tiên luồng chính chưa xử lý được gửi lúc nào.
    since: Instant,
    /// Lần cuối còn thấy kẹt.
    seen: Instant,
    /// Số lần đã tự dời con trỏ.
    moves: u32,
}

impl Follow {
    /// Đánh số sự kiện sắp gửi; chỉ giữ lại lần chuột di (hàng đợi được dọn ở mỗi lần chuột di, nên
    /// gõ phím lâu không rê chuột cũng không làm nó dài ra).
    fn sent(&mut self, now: Instant, moved: Option<Move>) -> u64 {
        self.seq += 1;
        if let Some(moved) = moved {
            self.pending.push_back(Pending { seq: self.seq, sent: now, moved });
        }
        self.seq
    }

    /// Bỏ các sự kiện luồng chính đã xử lý, rồi quyết định có tự dời con trỏ không: `None` khi luồng
    /// chính không kẹt (nó tự vẽ con trỏ), không thì chỗ đặt con trỏ trên mọi màn hình có mặt phẳng con
    /// trỏ chứa nó (soi gương thì nhiều màn hình; rỗng khi con trỏ tới màn hình không có).
    fn step(&mut self, now: Instant, s: &Shared) -> Option<Vec<(crtc::Handle, (i32, i32))>> {
        while self.pending.front().is_some_and(|p| p.seq <= s.seq) {
            self.pending.pop_front();
        }
        let stalled = self.pending.front().is_some_and(|p| now.saturating_duration_since(p.sent) >= STALL);
        if !stalled {
            return None;
        }
        let pos = predict(s.pos, self.pending.iter().map(|p| &p.moved), &s.outputs, s.main);
        Some(s.planes.iter().filter_map(|(crtc, plane)| plane.place(pos).map(|at| (*crtc, at))).collect())
    }

    fn follow(&mut self, now: Instant, share: &CursorShare, drm: &DrmDeviceFd) {
        let Some(places) = self.step(now, &share.lock()) else { return self.stall_over() };
        let since = self.pending.front().map_or(now, |p| p.sent);
        let stall = self.stall.get_or_insert(Stall { since, seen: now, moves: 0 });
        stall.seen = now;
        if !share.active.load(Ordering::Relaxed) {
            return;
        }
        let mut failed = None;
        for (crtc, at) in places {
            // Lệnh con trỏ kiểu cũ: chỉ dời mặt phẳng con trỏ, không đụng trạng thái KMS mà luồng chính
            // (DrmCompositor) giữ; khung sau của luồng chính đặt lại đúng chỗ của nó. Không bỏ lần dời
            // tới chỗ cũ: khung luồng chính vừa đưa lên có thể đã kéo con trỏ đi chỗ khác.
            #[allow(deprecated)]
            let moved = drm.move_cursor(crtc, at);
            match moved {
                Ok(()) => stall.moves += 1,
                Err(e) => failed = Some(e),
            }
        }
        if let Some(e) = failed {
            self.log(now, format_args!("Luồng input không dời được con trỏ: {e}"));
        }
    }

    /// Luồng chính đã chạy lại: ghi lại lần kẹt vừa qua nếu đã phải tự dời con trỏ.
    fn stall_over(&mut self) {
        if let Some(Stall { since, seen, moves }) = self.stall.take().filter(|s| s.moves > 0) {
            let ms = seen.saturating_duration_since(since).as_millis();
            self.log(seen, format_args!("Luồng chính kẹt ít nhất {ms} ms: luồng input tự dời con trỏ {moves} lần"));
        }
    }

    fn log(&mut self, now: Instant, line: std::fmt::Arguments<'_>) {
        if self.logged.is_none_or(|t| now.saturating_duration_since(t) >= LOG_EVERY) {
            self.logged = Some(now);
            eprintln!("{line}");
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use smithay::utils::Rectangle;

    fn ev<T>(time: u64, data: T) -> Ev<T> {
        Ev { time, device: InputDevice(Arc::new(DeviceInfo { id: "event0".into(), name: "touchpad".into(), caps: 0 })), data }
    }

    /// Đủ tám loại sự kiện cử chỉ, mỗi trường một giá trị riêng (cho test ở đây và ở `input::gestures`).
    pub(crate) fn gesture_events() -> Vec<InputEvent<ThreadInput>> {
        vec![
            InputEvent::GestureSwipeBegin { event: ev(1_000, Gesture { fingers: 3 }) },
            InputEvent::GestureSwipeUpdate { event: ev(2_000, SwipeStep { dx: 1.5, dy: -2.5 }) },
            InputEvent::GestureSwipeEnd { event: ev(3_000, GestureEnd { cancelled: true }) },
            InputEvent::GesturePinchBegin { event: ev(4_000, Gesture { fingers: 2 }) },
            InputEvent::GesturePinchUpdate { event: ev(5_000, PinchStep { dx: 0.25, dy: 0.75, scale: 1.25, rotation: -30.0 }) },
            InputEvent::GesturePinchEnd { event: ev(6_000, GestureEnd { cancelled: false }) },
            InputEvent::GestureHoldBegin { event: ev(7_000, Gesture { fingers: 4 }) },
            InputEvent::GestureHoldEnd { event: ev(8_000, GestureEnd { cancelled: true }) },
        ]
    }

    #[test]
    fn gesture_data_survives_the_copy_between_threads() {
        let mut events = gesture_events().into_iter();
        let Some(InputEvent::GestureSwipeBegin { event }) = events.next() else { panic!() };
        assert_eq!((Gesture::copy::<_, ThreadInput>(&event).fingers, event.time()), (3, 1_000));
        let Some(InputEvent::GestureSwipeUpdate { event }) = events.next() else { panic!() };
        let d = SwipeStep::copy::<ThreadInput>(&event);
        assert_eq!((d.dx, d.dy), (1.5, -2.5));
        let Some(InputEvent::GestureSwipeEnd { event }) = events.next() else { panic!() };
        assert!(GestureEnd::copy::<_, ThreadInput>(&event).cancelled);
        events.next();
        let Some(InputEvent::GesturePinchUpdate { event }) = events.next() else { panic!() };
        let d = PinchStep::copy::<ThreadInput>(&event);
        assert_eq!((d.dx, d.dy, d.scale, d.rotation), (0.25, 0.75, 1.25, -30.0));
        let Some(InputEvent::GesturePinchEnd { event }) = events.next() else { panic!() };
        assert!(!GestureEnd::copy::<_, ThreadInput>(&event).cancelled);
    }

    fn rect(x: i32, y: i32, w: i32, h: i32) -> Rectangle32 {
        Rectangle::new((x, y).into(), (w, h).into())
    }

    fn by(x: f64, y: f64) -> Move {
        Move::By((x, y).into())
    }

    #[test]
    fn prediction_clamps_like_the_main_thread() {
        let outputs = [rect(0, 0, 1000, 800), rect(1000, 0, 500, 400)];
        let moves = [by(900.0, 0.0), by(0.0, 700.0)];
        // Sang màn hình phải (thấp hơn) rồi đi xuống: bị giữ ở mép dưới của màn hình đó.
        let pos = predict((500.0, 100.0).into(), moves.iter(), &outputs, outputs[0]);
        assert_eq!(pos, clamp_to_rects(clamp_to_rects(Point::from((1400.0, 100.0)), &outputs) + Point::from((0.0, 700.0)), &outputs));
        assert_eq!(pos, (1400.0, 399.0).into());
        // Vị trí tuyệt đối đặt trên màn hình chính.
        let abs = [Move::To(Abs { x: 0.5, y: 0.25 })];
        assert_eq!(predict((1.0, 1.0).into(), abs.iter(), &outputs, outputs[1]), (1250.0, 100.0).into());
    }

    #[test]
    fn a_plane_is_placed_in_physical_pixels_with_the_hotspot() {
        let plane = Plane { rect: rect(1000, 0, 500, 400), scale: 2.0, offset: (-6.0, -4.0).into() };
        assert_eq!(plane.place((1010.0, 20.25).into()), Some((14, 37)));
        // Con trỏ ở màn hình khác: mặt phẳng này không theo được.
        assert_eq!(plane.place((999.0, 20.0).into()), None);
    }

    fn shared(seq: u64) -> Shared {
        let plane = Plane { rect: rect(0, 0, 1000, 800), scale: 1.0, offset: (0.0, 0.0).into() };
        let mut s = Shared { pos: (100.0, 100.0).into(), seq, outputs: vec![plane.rect], main: plane.rect, planes: HashMap::new() };
        s.planes.insert(crtc::Handle::from(std::num::NonZeroU32::new(7).unwrap()), plane);
        s
    }

    fn handle(id: u32) -> crtc::Handle {
        crtc::Handle::from(std::num::NonZeroU32::new(id).unwrap())
    }

    #[test]
    fn the_cursor_is_moved_only_while_the_main_thread_is_stuck() {
        let t0 = Instant::now();
        let ms = |n| t0 + Duration::from_millis(n);
        let mut f = Follow::default();
        // Luồng chính theo kịp: không đụng tới con trỏ. Phím không vào hàng đợi.
        f.sent(t0, Some(by(5.0, 0.0)));
        f.sent(t0, None);
        assert_eq!(f.pending.len(), 1);
        assert_eq!(f.step(t0, &shared(0)), None);
        assert_eq!(f.step(ms(40), &shared(1)), None);
        assert!(f.pending.is_empty());
        // Chờ cỡ một khung vẽ (20 ms) chưa phải kẹt: luồng chính tự vẽ con trỏ.
        f.sent(t0, Some(by(10.0, 0.0)));
        assert_eq!(f.step(ms(20), &shared(1)), None);
        // Kẹt: lần di đầu tiên chưa xử lý đã chờ quá 30 ms; con trỏ tới chỗ luồng chính sẽ tính sau
        // hai lần di đang chờ.
        f.sent(ms(35), Some(by(0.0, -200.0)));
        assert_eq!(f.step(ms(35), &shared(1)), Some(vec![(handle(7), (110, 0))]));
        // Chuột đi sang chỗ không có mặt phẳng con trỏ: chờ luồng chính.
        f.sent(ms(36), Some(by(5000.0, 0.0)));
        let mut away = shared(1);
        away.outputs.push(rect(1000, 0, 1000, 800));
        assert_eq!(f.step(ms(36), &away), Some(vec![]));
    }

    #[test]
    fn mirrored_screens_all_get_the_cursor() {
        let t0 = Instant::now();
        let mut f = Follow::default();
        let mut s = shared(0);
        // Soi gương: màn hình thứ hai cùng chỗ, tỉ lệ khác.
        s.planes.insert(handle(8), Plane { rect: rect(0, 0, 1000, 800), scale: 2.0, offset: (-3.0, -3.0).into() });
        f.sent(t0, Some(by(10.0, 0.0)));
        let mut moves = f.step(t0 + Duration::from_millis(31), &s).unwrap();
        moves.sort_by_key(|(crtc, _)| u32::from(*crtc));
        assert_eq!(moves, vec![(handle(7), (110, 100)), (handle(8), (217, 197))]);
    }

    /// libinput mở và đóng thiết bị nhờ luồng chính (`Request`), chờ trả lời mà không treo.
    #[test]
    fn libinput_opens_and_closes_devices_through_the_main_thread() {
        // libinput chỉ mở thiết bị udev đã nhận (có trong /run/udev/data): không có udevd (container
        // dựng gói trên CI) thì nó chờ 2 s rồi bỏ /dev/null mà không mở, test này không kiểm được gì.
        if !udev_initialized(Path::new("/dev/null")) {
            eprintln!("bỏ qua: udev chưa nhận /dev/null (không có udevd)");
            return;
        }
        let (requests, inbox) = channel::channel();
        let input = std::thread::spawn(move || Libinput::new_from_path(Opener(requests)).path_add_device("/dev/null").is_some());
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut seen = Vec::new();
        while !seen.contains(&"close") {
            assert!(Instant::now() < deadline, "luồng input chờ mãi: {seen:?}");
            match inbox.try_recv() {
                Ok(Request::Open { path, reply, .. }) => {
                    assert_eq!(path, Path::new("/dev/null"));
                    seen.push("open");
                    reply.send(std::fs::File::open(&path).map(OwnedFd::from).map_err(|_| libc::EIO)).unwrap();
                }
                Ok(Request::Close(_)) => seen.push("close"),
                Err(_) => std::thread::sleep(Duration::from_millis(5)),
            }
        }
        assert_eq!(seen, ["open", "close"]);
        // /dev/null không phải thiết bị nhập: libinput mở, thử, đóng, rồi báo không thêm được.
        assert!(!input.join().unwrap());
    }

    /// Cùng phép kiểm libinput làm trước khi mở thiết bị theo đường dẫn.
    fn udev_initialized(node: &Path) -> bool {
        use smithay::reexports::udev::{Device, DeviceType};
        use std::os::unix::fs::MetadataExt;
        std::fs::metadata(node)
            .ok()
            .and_then(|m| Device::from_devnum(DeviceType::Character, m.rdev()).ok())
            .is_some_and(|d| d.is_initialized())
    }
}
