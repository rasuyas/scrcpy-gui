//! Every scrcpy option, grouped into tabs and sections. The UI and the command line are both generated from `TABS`.

use std::collections::BTreeMap;

/// Options that are set, by flag name. An empty value means the flag is passed without `=value`.
pub type Values = BTreeMap<String, String>;

pub enum Kind {
    /// Checkbox.
    Flag,
    /// Free text, with common values offered in a drop-down.
    Text { hint: &'static str, presets: &'static [&'static str] },
    /// Checkbox with an optional text value.
    OptText { hint: &'static str, presets: &'static [&'static str] },
    /// Drop-down of `(value, label)`; the first entry shown is `default`, which leaves the flag out.
    Choice { default: &'static str, values: &'static [(&'static str, &'static str)] },
    /// Button that shows a list from the phone.
    List,
}

pub struct Opt {
    pub flag: &'static str,
    pub label: &'static str,
    pub help: &'static str,
    pub kind: Kind,
}

/// The section only applies, and is only shown, when `flag` is set to `value`.
pub struct Needs {
    pub flag: &'static str,
    pub value: Option<&'static str>,
}

impl Needs {
    pub fn met(&self, values: &Values) -> bool {
        values.get(self.flag).is_some_and(|v| self.value.is_none_or(|want| want == v))
    }
}

pub struct Section {
    pub title: &'static str,
    pub needs: Option<Needs>,
    pub opts: &'static [Opt],
}

impl Section {
    pub fn opts(&self, advanced: bool) -> impl Iterator<Item = &'static Opt> {
        self.opts.iter().filter(move |o| advanced != COMMON.contains(&o.flag))
    }

    pub fn applies(&self, values: &Values) -> bool {
        self.needs.as_ref().is_none_or(|n| n.met(values))
    }
}

pub struct Tab {
    pub icon: &'static str,
    pub title: &'static str,
    pub about: &'static str,
    pub sections: &'static [Section],
}

const fn flag(flag: &'static str, label: &'static str, help: &'static str) -> Opt {
    Opt { flag, label, help, kind: Kind::Flag }
}
const fn text(
    flag: &'static str,
    label: &'static str,
    hint: &'static str,
    presets: &'static [&'static str],
    help: &'static str,
) -> Opt {
    Opt { flag, label, help, kind: Kind::Text { hint, presets } }
}
const fn opt_text(
    flag: &'static str,
    label: &'static str,
    hint: &'static str,
    presets: &'static [&'static str],
    help: &'static str,
) -> Opt {
    Opt { flag, label, help, kind: Kind::OptText { hint, presets } }
}
const fn choice(
    flag: &'static str,
    label: &'static str,
    default: &'static str,
    values: &'static [(&'static str, &'static str)],
    help: &'static str,
) -> Opt {
    Opt { flag, label, help, kind: Kind::Choice { default, values } }
}
const fn list(flag: &'static str, label: &'static str, help: &'static str) -> Opt {
    Opt { flag, label, help, kind: Kind::List }
}
const fn section(title: &'static str, opts: &'static [Opt]) -> Section {
    Section { title, needs: None, opts }
}
const fn camera(title: &'static str, opts: &'static [Opt]) -> Section {
    Section { title, needs: Some(Needs { flag: "video-source", value: Some("camera") }), opts }
}

const BIT_RATES: &[&str] = &["2M", "4M", "8M", "12M", "16M", "25M", "50M"];
const BUFFERS: &[&str] = &["0", "50", "100", "200", "300"];
const ROTATIONS: &[(&str, &str)] = &[
    ("90", "Turn right"),
    ("180", "Upside down"),
    ("270", "Turn left"),
    ("flip0", "Mirror image"),
    ("flip90", "Mirror image, turn right"),
    ("flip180", "Mirror image, upside down"),
    ("flip270", "Mirror image, turn left"),
];

/// Options shown directly. All others are in the collapsed "Advanced settings" of their page.
pub const COMMON: &[&str] = &[
    // Start
    "tcpip",
    // Picture
    "max-size", "max-fps", "video-bit-rate", "video-codec", "orientation", "video-buffer",
    // Sound
    "no-audio", "audio-source", "audio-dup", "audio-buffer",
    // Controls
    "no-control", "otg", "keyboard", "mouse", "gamepad",
    // Phone
    "stay-awake", "turn-screen-off", "power-off-on-close", "show-touches", "start-app", "list-apps",
    // Window
    "fullscreen", "always-on-top", "window-borderless", "window-title",
    // Recording
    "record", "time-limit",
    // Camera
    "video-source", "camera-facing", "camera-size", "camera-fps", "camera-zoom", "camera-torch",
    // Extra screen
    "new-display", "flex-display",
];

/// Quality levels offered on the Start page. They also set the recommended bit rate.
pub const QUALITY: &[(&str, &str, [(&str, &str); 2])] = &[
    ("Faster", "For slow Wi-Fi", [("max-size", "1280"), ("max-fps", "30")]),
    ("Balanced", "Recommended", [("max-size", "1920"), ("max-fps", "60")]),
    ("Sharpest", "Best with a USB cable", [("max-size", "0"), ("max-fps", "60")]),
];

/// 16M for H.264 at 1920 and 60 fps, in proportion to the pixels per second, and less for formats that compress better.
/// None if a number is not valid.
pub fn recommended_bit_rate(values: &Values) -> Option<String> {
    let number = |flag, unset: f64| match values.get(flag).map_or("", |v| v.trim()) {
        "" | "0" => Some(unset),
        value => value.parse().ok().filter(|n: &f64| n.is_finite() && *n > 0.0),
    };
    // Without a limit, the phone decides: assume a sharp screen at 60 fps.
    let (size, fps) = (number("max-size", 2700.0)?, number("max-fps", 60.0)?);
    let format = match values.get("video-codec").map_or("", |v| v.as_str()) {
        "h265" | "vp9" => 0.6,
        "av1" => 0.5,
        _ => 1.0,
    };
    let mbps = 16.0 * (size / 1920.0).powi(2) * (fps / 60.0) * format;
    Some(format!("{}M", mbps.round().clamp(1.0, 100.0)))
}

fn filled(values: &Values, flag: &str) -> bool {
    values.get(flag).is_some_and(|v| !v.trim().is_empty())
}

type Override = (fn(&Values) -> bool, &'static str, &'static [&'static str]);

/// When a condition holds, scrcpy rejects or ignores the listed options, so they are left out and greyed out.
const OVERRIDES: &[Override] = &[
    (
        |v| v.contains_key("otg"),
        "Not used while \"Keyboard and mouse only\" is on.",
        &[
            "no-control", "stay-awake", "keep-active", "turn-screen-off", "show-touches", "power-off-on-close", "start-app",
            "record", "record-format", "display-id",
        ],
    ),
    (
        |v| v.contains_key("no-control"),
        "Not used while \"View only\" is on.",
        &["stay-awake", "keep-active", "turn-screen-off", "show-touches", "power-off-on-close", "start-app", "flex-display"],
    ),
    (
        |v| v.get("video-source").is_some_and(|s| s == "camera"),
        "Not used while showing the phone's camera.",
        &[
            "new-display", "display-id", "display-ime-policy", "vd-name", "flex-display", "vd-desktop-mode",
            "no-vd-system-decorations", "no-vd-destroy-content",
        ],
    ),
    (
        |v| v.get("video-source").is_some_and(|s| s == "camera") && filled(v, "camera-size"),
        "Not used while a camera picture size is set.",
        &["max-size", "camera-ar"],
    ),
    (|v| filled(v, "tcpip"), "Not used while a Wi-Fi address is set.", &["serial", "select-usb", "select-tcpip"]),
    (|v| filled(v, "serial"), "Not used while a phone is chosen.", &["select-usb", "select-tcpip"]),
];

/// Why the option has no effect at the moment, if so.
pub fn overridden(flag: &str, values: &Values) -> Option<&'static str> {
    OVERRIDES.iter().find(|(applies, _, flags)| flags.contains(&flag) && applies(values)).map(|(_, why, _)| *why)
}

pub const START: &Tab = &Tab {
    icon: "📱",
    title: "Start",
    about: "Connect your phone, then press Start mirroring.",
    sections: &[
        section(
            "Wi-Fi",
            &[opt_text(
                "tcpip",
                "Connect over Wi-Fi",
                "Address (optional)",
                &[],
                "Plug in the cable, turn this on and start once. After that you can unplug it.",
            )],
        ),
        section(
            "Choose the phone yourself",
            &[
                text("serial", "Phone serial number", "e.g. 0123456789abcdef", &[], "Filled in when you choose a phone above."),
                flag("select-usb", "Always use the phone on the cable", "For when another phone is connected over Wi-Fi."),
                flag("select-tcpip", "Always use the phone on Wi-Fi", "For when another phone is connected by cable."),
            ],
        ),
        section(
            "Connection details",
            &[
                text("port", "Local port range", "27183:27199", &[], "TCP port or range the computer listens on."),
                flag("force-adb-forward", "Force adb forward", "Do not try \"adb reverse\" to connect to the phone."),
                text("tunnel-host", "Tunnel host", "localhost", &[], "IP address of a remote adb tunnel. Implies adb forward."),
                text("tunnel-port", "Tunnel port", "0 (automatic)", &[], "TCP port of the adb tunnel. Implies adb forward."),
                flag("kill-adb-on-close", "Stop adb when finished", "adb is the helper program that talks to the phone."),
                flag("no-cleanup", "Skip cleanup", "Leave the helper on the phone and do not restore its settings."),
            ],
        ),
    ],
};

pub const TABS: &[&Tab] = &[
    START,
    &Tab {
        icon: "🖥",
        title: "Picture",
        about: "How sharp and smooth the phone's screen looks.",
        sections: &[
            section(
                "Quality",
                &[
                    text("max-size", "Picture size", "Full size", &["720", "1024", "1280", "1600", "1920", "2560", "3840"], "Longest side in pixels. Smaller is faster, larger is sharper."),
                    text("max-fps", "Smoothness", "No limit", &["15", "24", "30", "60", "90", "120", "144"], "Pictures per second. 60 is smooth, 30 is easier on slow Wi-Fi."),
                    text("video-bit-rate", "Detail", "8M", BIT_RATES, "Set for you when you change the size, smoothness or format. Higher looks better but needs a faster connection."),
                    choice(
                        "video-codec",
                        "Video format",
                        "Automatic",
                        &[("h264", "H.264 (works everywhere)"), ("h265", "H.265 (sharper)"), ("av1", "AV1 (rarely supported)"), ("vp8", "VP8"), ("vp9", "VP9")],
                        "Keep H.264 unless you know your phone supports another one.",
                    ),
                ],
            ),
            section(
                "Viewing",
                &[
                    choice("orientation", "Rotate the picture", "Do not rotate", ROTATIONS, "Turns the picture on this computer. The phone is not affected."),
                    text("video-buffer", "Smoothing delay", "0", BUFFERS, "In milliseconds. Try 50 to 200 if the picture stutters over Wi-Fi."),
                ],
            ),
            section(
                "Encoder",
                &[
                    text("video-encoder", "Encoder", "e.g. OMX.qcom.video.encoder.avc", &[], "Try another one if the default crashes. It must match the video format."),
                    text("video-codec-options", "Encoder options", "key[:type]=value,...", &[], "Android MediaFormat options."),
                    choice("min-size-alignment", "Size alignment", "Default (1)", &[("2", "2"), ("4", "4"), ("8", "8"), ("16", "16")], "Width and height will be multiples of this value."),
                    flag("ignore-video-encoder-constraints", "Ignore encoder limits", "Useful if the phone reports wrong encoder capabilities."),
                    flag("no-downsize-on-error", "Do not lower the size on error", "Fail instead of retrying with a smaller picture."),
                    list("list-encoders", "Encoders on this phone", "Video and audio encoders the phone offers."),
                ],
            ),
            section(
                "Rotation and crop",
                &[
                    choice(
                        "capture-orientation",
                        "Rotation on the phone",
                        "Default (0°)",
                        &[
                            ("90", "90° clockwise"),
                            ("180", "180°"),
                            ("270", "270° clockwise"),
                            ("flip0", "Flip"),
                            ("flip90", "Flip + 90°"),
                            ("flip180", "Flip + 180°"),
                            ("flip270", "Flip + 270°"),
                            ("@", "Lock to initial rotation"),
                            ("@0", "Lock to 0°"),
                            ("@90", "Lock to 90°"),
                            ("@180", "Lock to 180°"),
                            ("@270", "Lock to 270°"),
                            ("@flip0", "Lock to flip"),
                            ("@flip90", "Lock to flip + 90°"),
                            ("@flip180", "Lock to flip + 180°"),
                            ("@flip270", "Lock to flip + 270°"),
                        ],
                        "Also affects recordings.",
                    ),
                    choice("display-orientation", "Rotate the window only", "Do not rotate", ROTATIONS, "Recordings are not affected."),
                    text("angle", "Tilt (degrees)", "e.g. 23", &[], "Turns the picture clockwise by any angle."),
                    text("crop", "Crop", "width:height:x:y", &[], "Shows only part of the screen, measured with the phone upright."),
                ],
            ),
            section(
                "Playback",
                &[
                    choice("hwdec", "Hardware decoding", "Automatic", &[("disabled", "Off (software)"), ("d3d11va", "D3D11VA")], "Automatic uses the graphics card if it can, but not together with a smoothing delay."),
                    flag("no-video", "No picture", "Sound and control only."),
                    flag("no-video-playback", "Do not show the picture", "Useful to record without watching."),
                    flag("no-playback", "Do not show picture or play sound", "Useful to record in the background."),
                    flag("print-fps", "Log the frame rate", "Opens a console window that shows it."),
                ],
            ),
        ],
    },
    &Tab {
        icon: "🔊",
        title: "Sound",
        about: "Where the phone's sound plays. Needs Android 11 or newer.",
        sections: &[
            section(
                "Sound",
                &[
                    flag("no-audio", "Turn off sound", "Sound stays on the phone and is not sent to this computer."),
                    flag("audio-dup", "Play on both phone and computer", "Needs Android 13. You may hear an echo."),
                    choice(
                        "audio-source",
                        "What to listen to",
                        "Automatic",
                        &[
                            ("output", "Everything the phone plays"),
                            ("playback", "Apps only"),
                            ("mic", "Phone's microphone"),
                            ("mic-unprocessed", "Microphone, unprocessed"),
                            ("mic-camcorder", "Microphone, for video"),
                            ("mic-voice-recognition", "Microphone, for voice recognition"),
                            ("mic-voice-communication", "Microphone, for calls"),
                            ("voice-call", "Phone call"),
                            ("voice-call-uplink", "Phone call, your voice"),
                            ("voice-call-downlink", "Phone call, other person"),
                            ("voice-performance", "Karaoke (microphone + apps)"),
                        ],
                        "Automatic plays the phone's sound, or the microphone when showing the camera.",
                    ),
                    text("audio-buffer", "Smoothing delay", "50", &["20", "40", "50", "100", "200"], "In milliseconds. Try 100 or 200 if the sound crackles."),
                ],
            ),
            section(
                "Format",
                &[
                    choice("audio-codec", "Audio format", "Default (Opus)", &[("opus", "Opus"), ("aac", "AAC"), ("flac", "FLAC"), ("raw", "Raw (PCM 16-bit)")], "Try AAC if the phone has no Opus encoder."),
                    text("audio-bit-rate", "Audio bit rate", "128K", &["64K", "96K", "128K", "192K", "256K", "320K"], "Ignored for FLAC and raw."),
                    text("audio-encoder", "Encoder", "e.g. c2.android.opus.encoder", &[], "Must match the format. The Picture page can list encoders."),
                    text("audio-codec-options", "Encoder options", "key[:type]=value,...", &["flac-compression-level=8"], "Android MediaFormat options."),
                ],
            ),
            section(
                "Playback",
                &[
                    text("audio-output-buffer", "Output buffer (ms)", "10", &["5", "10", "20"], "Change only if the sound is robotic."),
                    flag("no-audio-playback", "Do not play sound", "Sound can still be recorded."),
                    flag("require-audio", "Stop if sound does not work", "Otherwise mirroring continues without sound."),
                ],
            ),
        ],
    },
    &Tab {
        icon: "🎮",
        title: "Controls",
        about: "How this computer controls the phone.",
        sections: &[
            section(
                "What you can do",
                &[
                    flag("no-control", "View only", "Watch the phone without being able to tap or type."),
                    flag("otg", "Keyboard and mouse only", "Controls the phone through the cable without showing its screen."),
                ],
            ),
            section(
                "Devices",
                &[
                    choice(
                        "keyboard",
                        "Keyboard",
                        "Standard",
                        &[("sdk", "Standard (chosen explicitly)"), ("uhid", "Like a real keyboard"), ("aoa", "Over USB (keyboard and mouse only)"), ("disabled", "Off")],
                        "\"Like a real keyboard\" can type every language and symbol.",
                    ),
                    choice(
                        "mouse",
                        "Mouse",
                        "Standard",
                        &[("sdk", "Standard (chosen explicitly)"), ("uhid", "Like a real mouse"), ("aoa", "Over USB (keyboard and mouse only)"), ("disabled", "Off")],
                        "\"Like a real mouse\" locks the pointer to the phone. Press the left Alt key to free it.",
                    ),
                    choice("gamepad", "Game controller", "Off", &[("uhid", "On"), ("aoa", "Over USB (keyboard and mouse only)")], "Use a controller plugged into this computer to play on the phone."),
                ],
            ),
            section(
                "Keyboard details",
                &[
                    flag("prefer-text", "Type letters as text", "Fixes some special characters, but breaks WASD in games."),
                    flag("raw-key-events", "Send raw keys only", "Ignores text input."),
                    flag("no-key-repeat", "Do not repeat held keys", "Can help performance in some games."),
                    text("shortcut-mod", "Shortcut key", "lalt,lsuper", &["lalt", "ralt", "lctrl", "rctrl", "lsuper", "rsuper", "lctrl,lsuper"], "Separate alternatives with a comma. lsuper is the left Windows key."),
                ],
            ),
            section(
                "Mouse details",
                &[
                    text("mouse-bind", "Mouse buttons", "bhsn:++++", &["bhsn:++++", "++++:bhsn", "++bh:++sn"], "Right, middle, 4th, 5th, then the same with Shift. + click, - ignore, b back, h home, s apps, n notifications."),
                    flag("no-mouse-hover", "Do not send mouse movement", "Only clicks and drags reach the phone."),
                ],
            ),
            section(
                "Clipboard and files",
                &[
                    flag("legacy-paste", "Paste by typing", "Try this if Ctrl+V does not work on the phone."),
                    flag("no-clipboard-autosync", "Do not share the clipboard", "Copying on one device no longer copies to the other."),
                    text("push-target", "Folder for dropped files", "/sdcard/Download/", &["/sdcard/Download/", "/sdcard/Movies/", "/sdcard/DCIM/Camera/"], "Files dragged onto the window are saved here on the phone."),
                ],
            ),
        ],
    },
    &Tab {
        icon: "🔋",
        title: "Phone",
        about: "What the phone does while it is mirrored.",
        sections: &[
            section(
                "Screen",
                &[
                    flag("turn-screen-off", "Turn off the phone's screen", "The picture keeps showing on this computer. Saves battery."),
                    flag("stay-awake", "Keep the phone awake", "The phone does not go to sleep while it is plugged in."),
                    flag("power-off-on-close", "Lock the phone when finished", "Turns the phone's screen off when you close the window."),
                    flag("show-touches", "Show finger touches", "Dots appear where someone touches the phone. Good for demonstrations."),
                ],
            ),
            section(
                "App",
                &[
                    text("start-app", "Open an app", "None", &[], "Opens this app when mirroring starts."),
                    list("list-apps", "Choose from the apps on the phone", "Takes a few seconds."),
                ],
            ),
            section(
                "Power",
                &[
                    flag("keep-active", "Keep the screen on without a charger", "Acts as if someone is using the phone."),
                    flag("no-power-on", "Do not wake the phone at the start", "Leaves the screen as it is."),
                    text("screen-off-timeout", "Screen timeout (seconds)", "Phone's setting", &["30", "60", "300", "600", "1800"], "Goes back to normal afterwards."),
                ],
            ),
        ],
    },
    &Tab {
        icon: "🗔",
        title: "Window",
        about: "How the phone's window looks on this computer.",
        sections: &[
            section(
                "Window",
                &[
                    flag("fullscreen", "Full screen", "Press F11 to switch back to a window."),
                    flag("always-on-top", "Keep on top", "The phone stays visible above other windows."),
                    flag("window-borderless", "Hide the title bar", "Press left Alt + Q to close the window."),
                    text("window-title", "Window name", "Phone's name", &[], "Useful when you mirror more than one phone."),
                ],
            ),
            section(
                "Behavior",
                &[
                    flag("no-window-aspect-ratio-lock", "Resize freely", "The window no longer keeps the phone's shape."),
                    flag("disable-screensaver", "Block the screensaver", "While mirroring."),
                    flag("no-window", "No window", "To only play sound or record. Opens a console window; press Ctrl+C there to stop."),
                ],
            ),
            section(
                "Position and size",
                &[
                    text("window-x", "Position from the left", "Automatic", &[], "In pixels."),
                    text("window-y", "Position from the top", "Automatic", &[], "In pixels."),
                    text("window-width", "Width", "Automatic", &[], "In pixels."),
                    text("window-height", "Height", "Automatic", &[], "In pixels."),
                ],
            ),
            section(
                "Appearance",
                &[
                    text("background-color", "Background color", "#222", &["#000", "#222", "#fff"], "Shown around the picture, as #RGB or #RRGGBB."),
                    choice("render-fit", "Fit the picture", "Automatic", &[("letterbox", "Keep the shape"), ("stretched", "Stretch"), ("unscaled", "Original size")], "How the picture fills the window."),
                    choice(
                        "render-driver",
                        "Graphics driver",
                        "Automatic",
                        &[
                            ("direct3d", "Direct3D 9"),
                            ("direct3d11", "Direct3D 11"),
                            ("direct3d12", "Direct3D 12"),
                            ("opengl", "OpenGL"),
                            ("opengles2", "OpenGL ES 2"),
                            ("vulkan", "Vulkan"),
                            ("gpu", "GPU"),
                            ("software", "Software"),
                        ],
                        "Try another one if the window stays black.",
                    ),
                    flag("no-mipmaps", "No mipmaps", "OpenGL only. Lower quality when the window is small."),
                ],
            ),
            section(
                "Troubleshooting",
                &[
                    choice("verbosity", "Log level", "Default (info)", &[("verbose", "Verbose"), ("debug", "Debug"), ("info", "Info"), ("warn", "Warning"), ("error", "Error")], "How much scrcpy reports."),
                    choice("pause-on-exit", "Console window", "Hidden", &[("true", "Show, and keep open"), ("if-error", "Show, and keep open on error"), ("false", "Show, and close at the end")], "Shows scrcpy's own messages."),
                    flag("no-terminal-title", "Keep the console title", "Do not rename the console window."),
                ],
            ),
        ],
    },
    &Tab {
        icon: "⏺",
        title: "Recording",
        about: "Save a video of the phone's screen.",
        sections: &[
            section(
                "Recording",
                &[
                    text("record", "Save a video to", "Not recording", &[], "Recording begins when mirroring starts and ends when you close the window."),
                    text("time-limit", "Stop after (seconds)", "Never", &["60", "300", "600", "3600"], "Also ends mirroring."),
                ],
            ),
            section(
                "File",
                &[
                    choice(
                        "record-format",
                        "File type",
                        "From the file name",
                        &[("mp4", "MP4"), ("mkv", "MKV"), ("m4a", "M4A"), ("mka", "MKA"), ("opus", "Opus"), ("aac", "AAC"), ("flac", "FLAC"), ("wav", "WAV")],
                        "Sound-only types need \"No picture\" and a matching audio format.",
                    ),
                    choice("record-orientation", "Rotate the video", "Do not rotate", &[("90", "Turn right"), ("180", "Upside down"), ("270", "Turn left")], "Only affects the recording."),
                ],
            ),
        ],
    },
    &Tab {
        icon: "📷",
        title: "Camera",
        about: "Show the phone's camera instead of its screen. Needs Android 12 or newer.",
        sections: &[
            section(
                "Show",
                &[choice("video-source", "What to show", "The phone's screen", &[("display", "The phone's screen (chosen explicitly)"), ("camera", "The phone's camera")], "You cannot control the phone while the camera is shown.")],
            ),
            camera(
                "Camera",
                &[
                    choice("camera-facing", "Which camera", "Automatic", &[("front", "Front (selfie)"), ("back", "Back"), ("external", "External")], "Phones can have several."),
                    text("camera-size", "Picture size", "Automatic", &["1280x720", "1920x1080", "2560x1440", "3840x2160"], "Width x height."),
                    text("camera-fps", "Smoothness", "30", &["24", "30", "60", "120", "240"], "Pictures per second."),
                    text("camera-zoom", "Zoom", "1", &["1", "1.5", "2", "3", "5"], "You can also zoom with left Alt + Up or Down."),
                    flag("camera-torch", "Turn on the light", "Uses the phone's flash."),
                ],
            ),
            camera(
                "Camera details",
                &[
                    text("camera-id", "Camera number", "e.g. 0", &[], "Selects one exact camera. Leave \"Which camera\" on Automatic."),
                    text("camera-ar", "Shape", "e.g. 16:9", &["sensor", "4:3", "16:9", "1:1"], "Picks a matching size."),
                    flag("camera-high-speed", "High-speed mode", "Needs a smoothness value. Only some sizes work."),
                ],
            ),
            section(
                "Look up on the phone",
                &[
                    list("list-cameras", "Cameras on this phone", "Shows their numbers."),
                    list("list-camera-sizes", "Camera sizes", "Shows sizes and frame rates."),
                ],
            ),
        ],
    },
    &Tab {
        icon: "➕",
        title: "Extra screen",
        about: "Use apps on a separate screen while the phone itself stays free.",
        sections: &[
            section(
                "Extra screen",
                &[opt_text("new-display", "Open an extra screen", "Same as phone", &["1280x720", "1920x1080", "1920x1080/420", "2560x1440"], "It may be empty at first: choose an app to open on the Phone page.")],
            ),
            Section {
                title: "Options",
                needs: Some(Needs { flag: "new-display", value: None }),
                opts: &[
                    flag("flex-display", "Resize with the window", "The extra screen always matches the window's size."),
                    flag("vd-desktop-mode", "Desktop mode", "Android 17 or newer. Apps may open in floating windows."),
                    flag("no-vd-system-decorations", "Hide system bars", "The screen stays empty unless an app is opened."),
                    flag("no-vd-destroy-content", "Keep apps open afterwards", "Moves them to the phone's own screen."),
                ],
            },
            section(
                "Other screens",
                &[
                    text("display-id", "Screen number", "0", &[], "Shows another screen that the phone already has."),
                    list("list-displays", "Screens on this phone", "Shows their numbers."),
                    choice(
                        "display-ime-policy",
                        "On-screen keyboard",
                        "Default",
                        &[("local", "On this screen"), ("fallback", "On the phone's own screen"), ("hide", "Hidden")],
                        "For extra screens only.",
                    ),
                    text("vd-name", "Extra screen name", "scrcpy", &[], "The name Android shows for it."),
                ],
            ),
        ],
    },
];

pub fn defaults() -> Values {
    [("max-size", "1920"), ("max-fps", "60"), ("video-bit-rate", "16M"), ("video-codec", "h264"), ("stay-awake", "")]
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .into()
}

/// The value to use for an option that is not set, if it is not scrcpy's default.
fn implied(flag: &str, values: &Values) -> Option<&'static str> {
    // Delayed pictures stay in the few slots that the hardware decoder has (12 for AV1), and scrcpy stops when they run out.
    let delayed = || values.get("video-buffer").and_then(|v| v.trim().parse().ok()).is_some_and(|ms: u32| ms > 0);
    (flag == "hwdec" && delayed()).then_some("disabled")
}

pub fn args(tabs: &[&Tab], values: &Values) -> Vec<String> {
    let mut args = Vec::new();
    for section in tabs.iter().flat_map(|t| t.sections).filter(|s| s.applies(values)) {
        for opt in section.opts.iter().filter(|o| overridden(o.flag, values).is_none()) {
            let Some(value) = values.get(opt.flag).map(|v| v.trim()).or_else(|| implied(opt.flag, values)) else { continue };
            match (&opt.kind, value) {
                (Kind::List, _) | (Kind::Text { .. } | Kind::Choice { .. }, "") => {}
                (_, "") => args.push(format!("--{}", opt.flag)),
                _ => args.push(format!("--{}={value}", opt.flag)),
            }
        }
    }
    args
}

/// The command as shown and copied, quoted for Windows PowerShell. Without `$`, backticks and quotes in a text it also works in cmd.
pub fn command_line(program: &str, args: &[String]) -> String {
    let mut line = program.to_owned();
    for arg in args {
        line.push(' ');
        if arg.chars().all(|c| c.is_alphanumeric() || "-_=./:\\+,#?@".contains(c)) {
            line.push_str(arg);
        } else {
            line.push('"');
            for c in arg.chars() {
                match c {
                    // For PowerShell, and then for scrcpy.
                    '"' => line.push_str("\\`\""),
                    '`' | '$' | '“' | '”' | '„' => line.extend(['`', c]),
                    _ => line.push(c),
                }
            }
            // Before the closing quote, a single backslash would escape it.
            line.push_str(if arg.ends_with('\\') { "\\\"" } else { "\"" });
        }
    }
    line
}
