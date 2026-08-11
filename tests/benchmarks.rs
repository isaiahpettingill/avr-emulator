use avr_emulator::{decode, Cpu, DataBus, IoBus, NoHooks, Profile, ProgramBus};
use std::time::Instant;

#[derive(Clone)]
struct Program {
    words: [u16; 64],
}
impl Program {
    fn new() -> Self {
        Self { words: [0; 64] }
    }
}
impl ProgramBus for Program {
    fn read_word(&mut self, address: u32) -> u16 {
        self.words[address as usize % self.words.len()]
    }
}
struct Data {
    bytes: [u8; 256],
}
impl DataBus for Data {
    fn read(&mut self, address: u32) -> u8 {
        self.bytes[address as usize % self.bytes.len()]
    }
    fn write(&mut self, address: u32, value: u8) {
        let index = address as usize % self.bytes.len();
        self.bytes[index] = value;
    }
}
struct Io {
    ports: [u8; 64],
}
impl IoBus for Io {
    fn read_io(&mut self, address: u8) -> u8 {
        self.ports[address as usize]
    }
    fn write_io(&mut self, address: u8, value: u8) {
        self.ports[address as usize] = value;
    }
}

#[test]
#[ignore = "throughput benchmark"]
fn deterministic_decode_and_execute_benchmark() {
    let start = Instant::now();
    let mut decode_checksum = 0u64;
    for profile in [
        Profile::avr(),
        Profile::avre(),
        Profile::avre_plus(),
        Profile::avrxm(),
        Profile::avrxt(),
    ] {
        for word in 0..=u16::MAX {
            if let Ok(decoded) = decode(word, profile) {
                decode_checksum =
                    decode_checksum.wrapping_add(u64::from(word) ^ u64::from(decoded.length));
            }
        }
    }
    let decode_elapsed = start.elapsed();

    let mut program = Program::new();
    program.words[0] = 0x0000;
    let mut data = Data { bytes: [0; 256] };
    let mut io = Io { ports: [0; 64] };
    let mut hooks = NoHooks;
    let mut cpu = Cpu::new(Profile::avre());
    let execute_start = Instant::now();
    let mut execute_checksum = 0u64;
    for _ in 0..100_000 {
        let result = cpu
            .step(&mut program, &mut data, &mut io, &mut hooks)
            .unwrap();
        execute_checksum = execute_checksum
            .wrapping_add(u64::from(result.cycles.min) + u64::from(result.pc_after));
        cpu.set_pc(0);
    }
    let execute_elapsed = execute_start.elapsed();
    let decode_rate = 327_680.0 / decode_elapsed.as_secs_f64();
    let execute_rate = 100_000.0 / execute_elapsed.as_secs_f64();
    println!("decode checksum={decode_checksum:#018x} words/s={decode_rate:.0}");
    println!("execute checksum={execute_checksum:#018x} instructions/s={execute_rate:.0}");
    assert_ne!(decode_checksum, 0);
    assert_ne!(execute_checksum, 0);
}
