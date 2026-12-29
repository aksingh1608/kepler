#![no_std]
#![no_main]

mod gate;
use esp_hal::{
    gpio::{Level, Output, OutputConfig},
    time::Instant,
    uart::{Config, Uart},
};

esp_bootloader_esp_idf::esp_app_desc!();

#[panic_handler]
fn panic(_: &core::panic::PanicInfo<'_>) -> ! {
    esp_hal::system::software_reset()
}

#[esp_hal::main]
fn main() -> ! {
    let peripherals = esp_hal::init(esp_hal::Config::default());
    // First application output, before UART setup. The switch must also
    // hold TRIG low during reset/ROM boot, before application code runs.
    let mut beam = Output::new(peripherals.GPIO4, Level::Low, OutputConfig::default());
    let mut uart = Uart::new(peripherals.UART0, Config::default().with_baudrate(115200))
        .unwrap()
        .with_rx(peripherals.GPIO44)
        .with_tx(peripherals.GPIO43);
    let mut gate = gate::Gate::default();
    let mut previous = false;
    let mut reply = &[][..];
    loop {
        let now = Instant::now().duration_since_epoch().as_millis();
        gate.tick(now);
        // Expiry must reach the pin even if another ON completes in this poll.
        if previous && !gate.on() {
            beam.set_low();
            previous = false;
        }
        // Neither partial lines, a busy transmitter nor a flood of commands
        // may postpone expiry. Poll one byte at a time.
        if reply.is_empty() && uart.read_ready() {
            let mut byte = [0];
            match uart.read(&mut byte) {
                Ok(1) => {
                    if let Some(line) = gate.feed(byte[0], now) {
                        reply = match line {
                            gate::ID => b"KEPLER-LASER 1\n",
                            "ON" => b"ON\n",
                            "OFF" => b"OFF\n",
                            "OK" => b"OK\n",
                            _ => b"ERR\n",
                        }
                    }
                }
                _ => {
                    gate.fault();
                    reply = b"ERR\n";
                }
            }
        }
        if gate.on() != previous {
            if gate.on() {
                beam.set_high()
            } else {
                beam.set_low()
            }
            previous = gate.on();
        }
        if !reply.is_empty() && uart.write_ready() {
            if matches!(uart.write(&reply[..1]), Ok(1)) {
                reply = &reply[1..];
            } else {
                beam.set_low();
                gate.fault();
                previous = false;
                reply = &[];
            }
        }
    }
}
