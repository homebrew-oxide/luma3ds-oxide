// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH
//! Clock, cache and head tracking of the New 3DS.

use bytemuck::Zeroable;
use ctru_services::cfgu::Cfg;
use ctru_services::hid::Keys;
use ctru_services::qtm::{CAL_CFG_BLK_ID, CalibrationData, Qtm, Status, TrackingData};
use ctru_sys::sync::Mutex;
use ctru_sys::{Horizon, Result, ResultCode, svc};
use luma_abi::svc::New3dsInfo;
use luma_module::require;

use crate::canvas::{Canvas, Color};
use crate::format::{Decimal, Text};
use crate::menu::{Item, Menu};
use crate::overlay::Overlay;
use crate::{input, status, system};

#[doc(alias = "menuCheckN3ds")]
pub const ITEM: Item = Item::open("New 3DS menu...", &MENU).visible_if(|| system::get().is_new_3ds);

const TITLE: &str = "New 3DS menu";

#[doc(alias = "N3DSMenu")]
static MENU: Menu = Menu {
    title: TITLE,
    items: &[
        Item::run_with_state(
            |f| {
                f.write_str(if info(New3dsInfo::L2CacheEnabled) != 0 {
                    "Disable L2 cache"
                } else {
                    "Enable L2 cache"
                })
            },
            |_| set_speed(is_fast(), info(New3dsInfo::L2CacheEnabled) == 0),
        ),
        Item::run_with_state(
            |f| {
                let clock = if is_fast() {
                    SLOW_CLOCK
                } else {
                    info(New3dsInfo::HigherClockRate)
                };
                write!(f, "Set clock rate to {clock}MHz")
            },
            |_| set_speed(!is_fast(), info(New3dsInfo::L2CacheEnabled) != 0),
        ),
        Item::run_with_state(
            |f| {
                f.write_str(if TRACKING.lock().status == Status::ENABLED {
                    "Temporarily disable Super-Stable 3D"
                } else {
                    "Temporarily enable Super-Stable 3D"
                })
            },
            |_| toggle_tracking(),
        )
        .visible_if(has_tracking),
        Item::run("Test parallax barrier positions", test_barrier).visible_if(has_tracking),
        Item::run("Super-Stable 3D calibration", calibrate).visible_if(has_tracking),
    ],
};

/// Clock of the Old 3DS in MHz.
const SLOW_CLOCK: i64 = 268;

/// The menu only exists where these values do.
fn info(parameter: New3dsInfo) -> i64 {
    require(luma_svc::new_3ds_info(parameter))
}

fn is_fast() -> bool {
    info(New3dsInfo::ClockRate) != SLOW_CLOCK
}

#[doc(alias("N3DSMenu_ChangeClockRate", "N3DSMenu_EnableDisableL2Cache"))]
fn set_speed(is_fast: bool, has_cache: bool) {
    const SET_SPEED: u32 = 10;

    let speed = u32::from(is_fast) | u32::from(has_cache) << 1;
    // SAFETY: the parameter is a set of flags.
    #[allow(unsafe_code)]
    let _ = unsafe { svc::kernel_set_state(SET_SPEED, [speed, 0, 0]) };
}

struct Tracking {
    service: Option<Qtm<Horizon>>,
    status: Status,
    /// The console has the service without the hardware.
    is_missing: bool,
}

static TRACKING: Mutex<Tracking> = Mutex::new(Tracking {
    service: None,
    status: Status::ENABLED,
    is_missing: false,
});

/// Runs on the thread of the menu before it opens the first time. Does nothing on an Old 3DS.
#[doc(alias = "menuInitializeQtm")]
pub(crate) fn start() {
    let system = system::get();
    if !system.is_new_3ds {
        return;
    }
    while !system.has_service("qtm:u") {
        svc::sleep_thread(250_000_000);
    }
    // All services of the module together have three sessions, so `gsp` has to share its own.
    for _ in 0..30 {
        if let Ok(session) = system::share_session(c"qtm:sp") {
            TRACKING.lock().service = Some(Qtm::from_session(session));
            break;
        }
        svc::sleep_thread(10_000_000);
    }
}

/// Closes the service, because its process ends soon.
pub fn stop() {
    TRACKING.lock().service = None;
}

fn tracking<T>(request: impl FnOnce(&Qtm<Horizon>) -> Result<T>) -> Result<T> {
    const CLOSED: ResultCode = ResultCode(-1);

    request(TRACKING.lock().service.as_ref().ok_or(CLOSED)?)
}

/// Whether the console can move the parallax barrier.
#[doc(alias = "N3DSMenu_CheckNotN2dsXl")]
fn has_tracking() -> bool {
    /// Byte of [`status::Console::mcu_info`] with the model of the console.
    const MODEL: usize = 9;
    const NEW_2DS_XL: u8 = 5;

    let tracking = TRACKING.lock();
    tracking.service.is_some()
        && !tracking.is_missing
        && status::console()
            .mcu_info
            .is_some_and(|info| info[MODEL] < NEW_2DS_XL)
}

/// Asks for the state of head tracking. Programs change it.
#[doc(alias = "N3DSMenu_UpdateStatus")]
pub(crate) fn update() {
    if !has_tracking() {
        return;
    }
    let current = tracking(Qtm::status);
    // The system turns head tracking off for some programs. If nobody did, there is no hardware.
    let is_missing = match current {
        Ok(Status::UNAVAILABLE) => !tracking(Qtm::is_current_app_blacklisted).unwrap_or(false),
        Ok(_) => false,
        Err(_) => true,
    };
    let mut state = TRACKING.lock();
    state.status = current.unwrap_or(state.status);
    state.is_missing = is_missing;
}

#[doc(alias = "N3DSMenu_ToggleSs3d")]
fn toggle_tracking() {
    let status = if TRACKING.lock().status == Status::ENABLED {
        Status::SS3D_DISABLED
    } else {
        Status::ENABLED
    };
    let _ = tracking(|qtm| qtm.set_status(status));
    update();
}

/// The barrier has this many positions.
const POSITIONS: u8 = 12;
/// Position while the barrier does not follow the eyes.
const NOT_TRACKING: u8 = 13;

#[doc(alias = "N3DSMenu_TestBarrierPositions")]
fn test_barrier(overlay: &Overlay) {
    let _ = tracking(Qtm::disable_auto_barrier_control);
    let position = tracking(Qtm::current_barrier_position).unwrap_or(0);
    test_barrier_with(overlay, position, |position| {
        let _ = tracking(|qtm| qtm.set_barrier_position(position));
    });
    let _ = tracking(Qtm::enable_auto_barrier_control);
}

fn test_barrier_with(overlay: &Overlay, mut position: u8, set: impl Fn(u8)) {
    while !system::should_close() {
        overlay.draw(|canvas| {
            canvas.print(10, 10, Color::TITLE, TITLE);
            let text = format_args!(
                "Use left/right to adjust the barrier's position.\n\n\
                 Each position corresponds to 5.2mm horizontal eye\n\
                 movement (assuming ideal viewing conditions).\n\n\
                 Once you figure out the ideal central position, you\n\
                 can then use it in the calibration submenu.\n\n\
                 Auto-barrier adjustment behavior is restored on\nexit.\n\n\
                 Barrier position: {position:2}\n"
            );
            canvas.print(10, 30, Color::WHITE, text);
        });
        let pressed = input::wait_timeout(1000);
        let step = if pressed.intersects(Keys::LEFT) {
            POSITIONS - 1
        } else if pressed.intersects(Keys::RIGHT) {
            1
        } else {
            0
        };
        if step != 0 {
            position = (position.min(POSITIONS - 1) + step) % POSITIONS;
            set(position);
        }
        if pressed.contains(Keys::B) {
            return;
        }
    }
}

/// The calibration in use, once it is known. Changes that are not saved last until the console
/// restarts.
#[doc(alias("lastQtmCal", "qtmCalRead"))]
static CALIBRATION: Mutex<Option<CalibrationData>> = Mutex::new(None);

fn read_calibration() -> Result<CalibrationData> {
    let mut calibration = CalibrationData::zeroed();
    let bytes = bytemuck::bytes_of_mut(&mut calibration);
    Cfg::open(&system::get().srv)?.config_info_blk8(CAL_CFG_BLK_ID, bytes)?;
    Ok(calibration)
}

#[doc(alias = "N3DSMenu_Ss3dCalibration")]
fn calibrate(overlay: &Overlay) {
    let position = tracking(Qtm::current_barrier_position).unwrap_or(NOT_TRACKING);
    if position < POSITIONS {
        let _ = tracking(Qtm::enable_auto_barrier_control);
    }
    let known = *CALIBRATION.lock();
    let page = CalibrationPage {
        calibration: known.or_else(|| read_calibration().ok()),
        position,
        eyes: TrackingData::zeroed(),
        is_tracking: position != NOT_TRACKING,
    };
    let calibration = page.show(
        overlay,
        || {
            (
                tracking(Qtm::current_barrier_position),
                tracking(Qtm::tracking_data),
            )
        },
        read_calibration,
        |calibration, save| {
            let _ = tracking(|qtm| qtm.set_calibration_data(calibration, save));
        },
    );
    *CALIBRATION.lock() = calibration;
}

struct CalibrationPage {
    /// `None` if it cannot be read.
    calibration: Option<CalibrationData>,
    position: u8,
    eyes: TrackingData,
    is_tracking: bool,
}

impl CalibrationPage {
    /// `sample` returns the position of the barrier and where the eyes are. `set` gets each new
    /// calibration, and whether it lasts. Returns the last one.
    fn show(
        mut self,
        overlay: &Overlay,
        sample: impl Fn() -> (Result<u8>, Result<TrackingData>),
        read: impl Fn() -> Result<CalibrationData>,
        set: impl Fn(&CalibrationData, bool),
    ) -> Option<CalibrationData> {
        while !system::should_close() {
            if self.is_tracking {
                let (position, eyes) = sample();
                self.position = position.unwrap_or(self.position);
                self.eyes = eyes.unwrap_or(self.eyes);
            }
            overlay.draw(|canvas| self.draw(canvas));

            let pressed = input::wait_timeout(15);
            if let Some(calibration) = &mut self.calibration {
                let steps = [
                    (Keys::LEFT, Keys::RIGHT, 1.0),
                    (Keys::DOWN, Keys::UP, 0.1),
                    (Keys::L, Keys::R, 0.01),
                ];
                let center = &mut calibration.center_barrier_position;
                let before = *center;
                for (less, more, step) in steps {
                    if pressed.intersects(less) {
                        *center = (12.0 + *center - step) % 12.0;
                    } else if pressed.intersects(more) {
                        *center = (*center + step) % 12.0;
                    }
                }
                let is_changed = *center != before;
                if is_changed || pressed.contains(Keys::A) {
                    set(calibration, pressed.contains(Keys::A));
                }
                if pressed.contains(Keys::Y) {
                    self.calibration = read().ok();
                    if let Some(calibration) = &self.calibration {
                        set(calibration, false);
                    }
                }
            }
            if pressed.contains(Keys::B) {
                break;
            }
        }
        self.calibration
    }

    fn draw(&self, canvas: &mut Canvas) {
        canvas.print(10, 10, Color::TITLE, TITLE);
        let calibration = match &self.calibration {
            _ if !self.is_tracking => {
                let text = "SS3D disabled or camera in use.\nPress B to exit this menu.\n";
                canvas.print(10, 30, Color::WHITE, text);
                return;
            }
            None => {
                let text = "Failed to read calibration data.\nPress B to exit this menu.\n";
                canvas.print(10, 30, Color::WHITE, text);
                return;
            }
            Some(calibration) => calibration,
        };
        let center = Decimal::padded(calibration.center_barrier_position, 2);
        let center = Text::<16>::new(center);
        let text = format_args!(
            "Right/Left:  +- 1\n\
             Up/Down:     +- 0.1\n\
             R/L:         +- 0.01\n\
             A:           save to system config\n\
             Y:           reload last saved calibration\n\
             B:           exit this menu\n\n\
             Center position:          {:<5}\n\n\
             Current barrier position: {:<2}\n\
             Current eye distance:     {:<2} cm\n\
             Optimal eye distance:     {:<2} cm\n",
            center.as_str(),
            self.position,
            centimeters(self.eyes.eye_to_camera_distance()),
            centimeters(calibration.viewing_distance),
        );
        canvas.print(10, 30, Color::WHITE, text);
    }
}

fn centimeters(millimeters: f32) -> i32 {
    libm::roundf(millimeters / 10.0) as i32
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::assert_page;

    #[test]
    fn barrier_test_looks_like_the_original() {
        assert_page("barrier", |overlay| test_barrier_with(overlay, 13, |_| {}));
    }

    #[test]
    fn calibration_looks_like_the_original() {
        let calibration = CalibrationData {
            center_barrier_position: 0.25,
            viewing_distance: 352.0,
            ..Zeroable::zeroed()
        };
        let eyes = TrackingData {
            eye_world_coordinates: [[-0.08, 0.01], [0.09, 0.02]],
            ..Zeroable::zeroed()
        };
        let check = |name, position, can_read: bool| {
            let read = || can_read.then_some(calibration).ok_or(ResultCode(-1));
            let page = CalibrationPage {
                calibration: read().ok(),
                position,
                eyes: TrackingData::zeroed(),
                is_tracking: position != NOT_TRACKING,
            };
            assert_page(name, |overlay| {
                page.show(overlay, || (Ok(position), Ok(eyes)), read, |_, _| {});
            });
        };
        check("calibration", 7, true);
        check("no_calibration", 7, false);
        check("no_tracking", 13, true);
    }
}
