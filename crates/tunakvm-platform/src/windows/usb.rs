//! Conservative physical USB classification; diagnostic enumeration remains available.
pub use crate::services::UsbDeviceCategory;
pub struct UsbFacts<'a> {
    pub classes: Vec<&'a str>,
    pub descriptors: String,
    pub removable: bool,
}
pub fn classify(f: &UsbFacts<'_>) -> UsbDeviceCategory {
    use UsbDeviceCategory::*;
    let text = f.descriptors.to_ascii_lowercase();
    let has = |class: &str| f.classes.iter().any(|c| c.eq_ignore_ascii_case(class));
    if text.contains("usbhub")
        || text.contains("root hub")
        || text.contains("usb hub")
        || text.contains("class_09")
        || text.contains("集线器")
    {
        return Hub;
    }
    if has("Bluetooth") || has("Net") || text.contains("bthusb") {
        return Wireless;
    }
    if has("Keyboard")
        || has("Mouse")
        || text.contains("hid_device_system_keyboard")
        || text.contains("hid_device_system_mouse")
    {
        return BasicInput;
    }
    // Integrated lighting/cooling controllers sometimes incorrectly advertise removable ports.
    if ["mystic light", "lq-digital", "rgb controller", "aura led"]
        .iter()
        .any(|name| text.contains(name))
    {
        return Internal;
    }
    if !f.removable
        && (has("Camera")
            || has("Image")
            || has("Biometric")
            || text.contains("integrated")
            || text.contains("internal")
            || text.contains("fingerprint"))
    {
        return Internal;
    }
    if !f.removable {
        return Internal;
    }
    if has("DiskDrive") || text.contains("usbstor") || text.contains("uaspstor") {
        return Storage;
    }
    if has("Ports")
        || [
            "ch340", "ch341", "cp210", "ftdi", "ftdibus", "st-link", "j-link", "usbser",
        ]
        .iter()
        .any(|k| text.contains(k))
    {
        return DebugSerial;
    }
    if [
        "xinput",
        "xusb",
        "gamepad",
        "game controller",
        "joystick",
        "游戏控制器",
        "usage_0004",
        "usage_0005",
    ]
    .iter()
    .any(|k| text.contains(k))
    {
        return GameController;
    }
    External
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn excludes_system_subtrees_before_considering_external_functions() {
        for (classes, text, removable, expected) in [
            (vec!["USB"], "USB Root Hub", true, UsbDeviceCategory::Hub),
            (
                vec!["Bluetooth"],
                "英特尔(R) 无线 Bluetooth(R)",
                true,
                UsbDeviceCategory::Wireless,
            ),
            (
                vec!["HIDClass", "Keyboard"],
                "Composite",
                true,
                UsbDeviceCategory::BasicInput,
            ),
            (
                vec!["Biometric"],
                "Fingerprint",
                false,
                UsbDeviceCategory::Internal,
            ),
            (
                vec!["DiskDrive"],
                "USBSTOR",
                true,
                UsbDeviceCategory::Storage,
            ),
            (
                vec!["Ports"],
                "CP210x",
                true,
                UsbDeviceCategory::DebugSerial,
            ),
            (
                vec!["HIDClass"],
                "XInput gamepad",
                true,
                UsbDeviceCategory::GameController,
            ),
            (
                vec!["MEDIA"],
                "USB Audio",
                true,
                UsbDeviceCategory::External,
            ),
            (
                vec!["Camera"],
                "USB capture",
                true,
                UsbDeviceCategory::External,
            ),
        ] {
            assert_eq!(
                classify(&UsbFacts {
                    classes,
                    descriptors: text.into(),
                    removable
                }),
                expected
            );
        }
    }
}
