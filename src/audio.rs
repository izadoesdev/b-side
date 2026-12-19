use serde_json::Value;

pub struct Output {
    pub name: String,
    pub format: String,
    pub advice: &'static str,
}

pub fn current() -> Option<Output> {
    let result = std::process::Command::new("/usr/sbin/system_profiler")
        .args(["SPAudioDataType", "-json", "-timeout", "5"])
        .output()
        .ok()?;
    if !result.status.success() {
        return None;
    }
    parse(&serde_json::from_slice(&result.stdout).ok()?)
}

fn parse(report: &Value) -> Option<Output> {
    let device = report["SPAudioDataType"]
        .as_array()?
        .iter()
        .filter_map(|group| group["_items"].as_array())
        .flatten()
        .find(|d| d["coreaudio_default_audio_output_device"] == "spaudio_yes")?;
    let transport = match device["coreaudio_device_transport"].as_str() {
        Some("coreaudio_device_type_bluetooth" | "coreaudio_device_type_bluetoothle") => {
            "Bluetooth"
        }
        Some("coreaudio_device_type_builtin") => "Built-in",
        Some("coreaudio_device_type_usb") => "USB",
        Some("coreaudio_device_type_airplay") => "AirPlay",
        Some("coreaudio_device_type_virtual") => "Virtual",
        Some("coreaudio_device_type_hdmi") => "HDMI",
        _ => "Mac output",
    };
    let rate = device["coreaudio_device_srate"]
        .as_f64()
        .filter(|v| *v > 0.);
    let channels = device["coreaudio_device_output"].as_u64();
    let mut parts = vec![transport.to_owned()];
    if let Some(hz) = rate {
        parts.push(format!("{} kHz", hz / 1000.));
    }
    match channels {
        Some(1) => parts.push("Mono".into()),
        Some(2) => parts.push("Stereo".into()),
        Some(n) if n > 2 => parts.push(format!("{n} channels")),
        _ => {}
    }
    let advice = if transport == "Bluetooth" {
        if channels == Some(1) || rate.is_some_and(|hz| hz < 44100.) {
            "Possible call mode. Try the Mac microphone under Input to restore stereo."
        } else {
            "Use a wired connection to avoid Bluetooth compression."
        }
    } else {
        "The Mac output format can differ from the quality Spotify delivers."
    };
    Some(Output {
        name: device["_name"].as_str()?.to_owned(),
        format: parts.join("  ·  "),
        advice,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn output_ignores_microphone_and_distinguishes_call_mode() {
        let mut report = json!({"SPAudioDataType":[{"_items":[
            {"_name":"Mic","coreaudio_default_audio_input_device":"spaudio_yes","coreaudio_device_srate":16000},
            {"_name":"Headphones","coreaudio_default_audio_output_device":"spaudio_yes","coreaudio_device_transport":"coreaudio_device_type_bluetooth","coreaudio_device_srate":44100,"coreaudio_device_output":2}
        ]}]});
        let output = parse(&report).unwrap();
        assert_eq!(output.name, "Headphones");
        assert_eq!(output.format, "Bluetooth  ·  44.1 kHz  ·  Stereo");
        let dev = &mut report["SPAudioDataType"][0]["_items"][1];
        dev["coreaudio_device_srate"] = json!(16000);
        dev["coreaudio_device_output"] = json!(1);
        assert_ne!(parse(&report).unwrap().advice, output.advice);
        assert!(parse(&json!({})).is_none());
    }

    #[test]
    #[ignore = "Requires a Mac with an active audio output"]
    fn mac_output() {
        let output = current().expect("default output");
        println!("{}", output.format);
        assert!(!output.name.is_empty());
    }
}
