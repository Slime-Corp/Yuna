//! Compares how Yuna and libdisplay-info name the monitors of this machine, from the files where the kernel gives their
//! EDIDs: no display device is opened. A serial number is never printed.

fn main() {
    for connector in std::fs::read_dir("/sys/class/drm").expect("the connectors") {
        let path = connector.expect("a connector").path();
        let Ok(edid) = std::fs::read(path.join("edid")) else {
            continue;
        };
        if edid.is_empty() {
            continue;
        }
        let ours = yuna_kms::Monitor::read(&edid);
        let theirs = yuna_kms_reference::monitor(&edid);
        let theirs = theirs.map(|theirs| yuna_kms::Monitor {
            model: theirs.model.trim_matches(' ').to_owned(),
            serial: theirs
                .serial
                .map(|serial| serial.trim_matches(' ').to_owned()),
            ..theirs
        });
        let same = ours == theirs;
        let name = ours.map_or("nobody".to_owned(), |ours| {
            format!("{} {}", ours.maker, ours.model)
        });
        println!(
            "{}: {name}, {}",
            path.display(),
            if same {
                "as libdisplay-info"
            } else {
                "otherwise than libdisplay-info"
            }
        );
    }
}
