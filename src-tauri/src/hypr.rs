//! Opens the main window floating, at a size that fits the layout, under
//! Hyprland.
//!
//! A tiling compositor stretches a new window over the whole workspace, which
//! is far too wide for this app. Where `HYPRLAND_INSTANCE_SIGNATURE` is set,
//! the window is found through `hyprctl clients -j` by process id, then made
//! floating, sized and centred. Every other desktop is left alone, and a
//! missing or failing `hyprctl` only costs a warning.
//!
//! Hyprland 0.55 replaced the old dispatcher words with Lua calls, so both
//! forms are built and the old one is the fallback when the Lua one is
//! refused. The parts that decide things are pure and tested; running
//! `hyprctl` is a thin layer on top.

use serde_json::Value;

/// The size the layout is designed for.
const WANTED_WIDTH: i64 = 1280;
/// The size the layout is designed for.
const WANTED_HEIGHT: i64 = 800;
/// Room left around the window inside the monitor's usable area.
const MARGIN: i64 = 24;

/// A monitor's usable area, in the compositor's logical pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Area {
    pub x: i64,
    pub y: i64,
    pub width: i64,
    pub height: i64,
}

/// Where the window goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Placement {
    pub x: i64,
    pub y: i64,
    pub width: i64,
    pub height: i64,
}

/// The address of the mapped window owned by process `pid`, from the output
/// of `hyprctl clients -j`. `None` while the window does not exist yet.
pub fn find_window_address(clients_json: &str, pid: u32) -> Option<String> {
    let clients: Value = serde_json::from_str(clients_json).ok()?;
    clients
        .as_array()?
        .iter()
        .find(|client| {
            client["pid"].as_u64() == Some(u64::from(pid))
                && client["mapped"].as_bool() != Some(false)
        })
        .and_then(|client| client["address"].as_str())
        .map(str::to_owned)
}

/// The usable area of the focused monitor (or the first one) from the output
/// of `hyprctl monitors -j`: its size in logical pixels minus the space bars
/// reserve.
pub fn focused_area(monitors_json: &str) -> Option<Area> {
    let monitors: Value = serde_json::from_str(monitors_json).ok()?;
    let monitors = monitors.as_array()?;
    let monitor = monitors
        .iter()
        .find(|monitor| monitor["focused"].as_bool() == Some(true))
        .or_else(|| monitors.first())?;
    let scale = monitor["scale"].as_f64().filter(|scale| *scale > 0.0)?;
    // `width` and `height` are the panel's own; an odd transform (90 or 270
    // degrees, flipped or not) turns the panel on its side.
    let turned: bool = monitor["transform"].as_i64().unwrap_or(0) % 2 != 0;
    let (width_key, height_key) = if turned {
        ("height", "width")
    } else {
        ("width", "height")
    };
    // Rounded to whole pixels on purpose.
    let logical =
        |key: &str| -> Option<i64> { Some((monitor[key].as_f64()? / scale).round() as i64) };
    let reserved = |index: usize| monitor["reserved"][index].as_i64().unwrap_or(0);
    let (left, top, right, bottom) = (reserved(0), reserved(1), reserved(2), reserved(3));
    Some(Area {
        x: monitor["x"].as_i64()? + left,
        y: monitor["y"].as_i64()? + top,
        width: logical(width_key)? - left - right,
        height: logical(height_key)? - top - bottom,
    })
}

/// The wanted size, clamped to `area` less a margin, and centred in it.
pub fn placement(area: Area) -> Placement {
    let width = WANTED_WIDTH.min(area.width - 2 * MARGIN).max(1);
    let height = WANTED_HEIGHT.min(area.height - 2 * MARGIN).max(1);
    Placement {
        x: area.x + (area.width - width) / 2,
        y: area.y + (area.height - height) / 2,
        width,
        height,
    }
}

/// The `hyprctl dispatch` arguments in the Lua form of Hyprland 0.55 and up.
pub fn lua_dispatches(address: &str, place: Placement) -> Vec<String> {
    let window = format!("window=\"address:{address}\"");
    vec![
        format!("hl.dsp.window.float({{action=\"enable\", {window}}})"),
        format!(
            "hl.dsp.window.resize({{x={}, y={}, relative=false, {window}}})",
            place.width, place.height
        ),
        format!(
            "hl.dsp.window.move({{x={}, y={}, relative=false, {window}}})",
            place.x, place.y
        ),
    ]
}

/// The `hyprctl dispatch` arguments in the older dispatcher-word form.
pub fn legacy_dispatches(address: &str, place: Placement) -> Vec<String> {
    vec![
        format!("setfloating address:{address}"),
        format!(
            "resizewindowpixel exact {} {},address:{address}",
            place.width, place.height
        ),
        format!(
            "movewindowpixel exact {} {},address:{address}",
            place.x, place.y
        ),
    ]
}

/// Whether `hyprctl dispatch` printed success. Hyprland answers `ok`; a
/// rejected dispatcher answers `error: ...` (and still exits with 0).
fn dispatch_accepted(output: &str) -> bool {
    let reply = output.trim();
    reply == "ok" || reply.starts_with("info:")
}

/// Under Hyprland on Linux, floats, sizes and centres the main window once it
/// is mapped. Returns at once; the work runs on its own thread.
#[cfg(target_os = "linux")]
pub fn place_main_window() {
    if std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_none() {
        return;
    }
    let spawned = std::thread::Builder::new()
        .name("hypr-placement".to_owned())
        .spawn(|| {
            if let Err(error) = run(std::process::id()) {
                tracing::warn!(%error, "could not place the window under Hyprland");
            }
        });
    if let Err(error) = spawned {
        tracing::warn!(%error, "could not start the Hyprland placement thread");
    }
}

/// Other platforms have nothing to do.
#[cfg(not(target_os = "linux"))]
pub fn place_main_window() {}

/// How long to wait for the window to appear, and how often to look.
#[cfg(target_os = "linux")]
const POLL_ATTEMPTS: u32 = 30;
#[cfg(target_os = "linux")]
const POLL_INTERVAL: std::time::Duration = std::time::Duration::from_millis(100);

/// Runs `hyprctl` with `args` and returns what it printed.
#[cfg(target_os = "linux")]
fn hyprctl(args: &[&str]) -> Result<String, String> {
    let mut command = std::process::Command::new("hyprctl");
    fitgal_core::host_env::use_host_env(&mut command);
    let output = command
        .args(args)
        .output()
        .map_err(|error| format!("hyprctl could not run: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "hyprctl {} failed: {}",
            args.join(" "),
            output.status
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// Finds the window of `pid`, then dispatches the placement.
#[cfg(target_os = "linux")]
fn run(pid: u32) -> Result<(), String> {
    let mut address: Option<String> = None;
    for _ in 0..POLL_ATTEMPTS {
        address = find_window_address(&hyprctl(&["clients", "-j"])?, pid);
        if address.is_some() {
            break;
        }
        std::thread::sleep(POLL_INTERVAL);
    }
    let address = address.ok_or("the window did not appear in time")?;
    let area = focused_area(&hyprctl(&["monitors", "-j"])?).ok_or("no usable monitor found")?;
    let place = placement(area);

    let lua = lua_dispatches(&address, place);
    let legacy = legacy_dispatches(&address, place);
    for (lua, legacy) in lua.iter().zip(&legacy) {
        if dispatch_accepted(&hyprctl(&["dispatch", lua])?) {
            continue;
        }
        let reply = hyprctl(&["dispatch", legacy])?;
        if !dispatch_accepted(&reply) {
            return Err(format!("Hyprland refused `{legacy}`: {}", reply.trim()));
        }
    }
    tracing::info!(%address, ?place, "placed the window under Hyprland");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLIENTS: &str = r#"[
        {"address":"0xaaa","mapped":true,"pid":100,"class":"foot"},
        {"address":"0xbbb","mapped":false,"pid":200,"class":"fitgal-dl"},
        {"address":"0xccc","mapped":true,"pid":200,"class":"fitgal-dl"}
    ]"#;

    const MONITORS: &str = r#"[
        {"id":0,"x":0,"y":0,"width":1920,"height":1200,"scale":1.0,
         "reserved":[0,60,0,0],"focused":false},
        {"id":1,"x":1920,"y":0,"width":2560,"height":1440,"scale":2.0,
         "reserved":[0,30,0,10],"focused":true}
    ]"#;

    #[test]
    fn the_window_is_found_by_pid_and_only_once_mapped() {
        assert_eq!(find_window_address(CLIENTS, 200).as_deref(), Some("0xccc"));
        assert_eq!(find_window_address(CLIENTS, 100).as_deref(), Some("0xaaa"));
        assert_eq!(find_window_address(CLIENTS, 300), None);
        assert_eq!(find_window_address("not json", 100), None);
        assert_eq!(find_window_address("[]", 100), None);
    }

    #[test]
    fn the_focused_monitor_gives_its_logical_usable_area() {
        assert_eq!(
            focused_area(MONITORS),
            Some(Area {
                x: 1920,
                y: 30,
                width: 1280,
                height: 680
            })
        );
    }

    #[test]
    fn without_a_focused_monitor_the_first_is_used() {
        let json =
            r#"[{"x":0,"y":0,"width":1920,"height":1200,"scale":1.0,"reserved":[0,60,0,0]}]"#;
        assert_eq!(
            focused_area(json),
            Some(Area {
                x: 0,
                y: 60,
                width: 1920,
                height: 1140
            })
        );
        assert_eq!(focused_area("[]"), None);
        assert_eq!(focused_area("oops"), None);
    }

    #[test]
    fn a_turned_monitor_swaps_its_width_and_height() {
        for transform in [1, 3, 5, 7] {
            let json = format!(
                r#"[{{"x":0,"y":0,"width":1920,"height":1080,"scale":1.0,"transform":{transform},"reserved":[0,0,0,0]}}]"#
            );
            assert_eq!(
                focused_area(&json),
                Some(Area {
                    x: 0,
                    y: 0,
                    width: 1080,
                    height: 1920
                }),
                "transform {transform}"
            );
        }
        let flipped = r#"[{"x":0,"y":0,"width":1920,"height":1080,"scale":1.0,"transform":4,"reserved":[0,0,0,0]}]"#;
        assert_eq!(focused_area(flipped).unwrap().width, 1920);
    }

    #[test]
    fn a_big_monitor_gets_the_wanted_size_centred() {
        let place = placement(Area {
            x: 0,
            y: 60,
            width: 1920,
            height: 1140,
        });
        assert_eq!(
            place,
            Placement {
                x: 320,
                y: 230,
                width: 1280,
                height: 800
            }
        );
    }

    #[test]
    fn a_small_monitor_clamps_the_size() {
        let place = placement(Area {
            x: 1920,
            y: 30,
            width: 1280,
            height: 680,
        });
        assert_eq!(
            place,
            Placement {
                x: 1920 + 24,
                y: 30 + 24,
                width: 1232,
                height: 632
            }
        );
    }

    #[test]
    fn dispatch_arguments_name_the_window() {
        let place = Placement {
            x: 320,
            y: 230,
            width: 1280,
            height: 800,
        };
        assert_eq!(
            lua_dispatches("0xccc", place),
            vec![
                r#"hl.dsp.window.float({action="enable", window="address:0xccc"})"#,
                r#"hl.dsp.window.resize({x=1280, y=800, relative=false, window="address:0xccc"})"#,
                r#"hl.dsp.window.move({x=320, y=230, relative=false, window="address:0xccc"})"#,
            ]
        );
        assert_eq!(
            legacy_dispatches("0xccc", place),
            vec![
                "setfloating address:0xccc",
                "resizewindowpixel exact 1280 800,address:0xccc",
                "movewindowpixel exact 320 230,address:0xccc",
            ]
        );
    }

    #[test]
    fn only_ok_and_info_replies_count_as_accepted() {
        assert!(dispatch_accepted("ok\n"));
        assert!(dispatch_accepted("info: nothing to do"));
        assert!(!dispatch_accepted("error: bad dispatcher"));
        assert!(!dispatch_accepted(""));
    }
}
