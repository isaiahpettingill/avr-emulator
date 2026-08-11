use avr_emulator::{
    decode, AddressMode, Cpu, DataBus, ExecutionHooks, IoBus, OpcodeKind, Profile, ProgramBus,
    StepEvent, FLAG_C, FLAG_H, FLAG_I, FLAG_Z,
};

#[derive(Clone)]
struct Program {
    words: [u16; 32],
}
impl Program {
    fn new() -> Self {
        Self { words: [0; 32] }
    }
}
impl ProgramBus for Program {
    fn read_word(&mut self, address: u32) -> u16 {
        self.words[address as usize % self.words.len()]
    }
}
struct Data {
    bytes: [u8; 0x10000],
}
impl Data {
    fn new() -> Self {
        Self {
            bytes: [0; 0x10000],
        }
    }
}
impl DataBus for Data {
    fn read(&mut self, address: u32) -> u8 {
        self.bytes[address as usize & 0xffff]
    }
    fn write(&mut self, address: u32, value: u8) {
        self.bytes[address as usize & 0xffff] = value;
    }
}
struct Io {
    ports: [u8; 64],
}
impl Io {
    fn new() -> Self {
        Self { ports: [0; 64] }
    }
}
impl IoBus for Io {
    fn read_io(&mut self, address: u8) -> u8 {
        self.ports[address as usize]
    }
    fn write_io(&mut self, address: u8, value: u8) {
        self.ports[address as usize] = value;
    }
}
struct Hooks {
    spm: Option<u32>,
    sleep: bool,
    broke: bool,
    wdr: bool,
}
impl Hooks {
    fn new() -> Self {
        Self {
            spm: None,
            sleep: false,
            broke: false,
            wdr: false,
        }
    }
}
impl ExecutionHooks for Hooks {
    fn spm(&mut self, operation: avr_emulator::SpmOperation) {
        self.spm = Some(operation.address);
    }
    fn sleep(&mut self, _: avr_emulator::SleepMode) {
        self.sleep = true;
    }
    fn break_instruction(&mut self) {
        self.broke = true;
    }
    fn watchdog_reset(&mut self) {
        self.wdr = true;
    }
}

fn run(
    word: u16,
    _profile: Profile,
    cpu: &mut Cpu,
    program: &mut Program,
    data: &mut Data,
    io: &mut Io,
    hooks: &mut Hooks,
) -> avr_emulator::StepResult {
    program.words[0] = word;
    cpu.set_pc(0);
    cpu.step(program, data, io, hooks).unwrap()
}

#[test]
fn decoder_classifies_every_word_without_collisions() {
    for profile in [
        Profile::avr(),
        Profile::avre(),
        Profile::avre_plus(),
        Profile::avrxm(),
        Profile::avrxt(),
    ] {
        for word in 0..=u16::MAX {
            match decode(word, profile) {
                Ok(i) => assert!(i.length == 1 || i.length == 2),
                Err(avr_emulator::DecodeError::Reserved { word: reserved }) => {
                    assert_eq!(reserved, word)
                }
                Err(avr_emulator::DecodeError::Unsupported {
                    word: unsupported, ..
                }) => assert_eq!(unsupported, word),
                Err(error) => panic!("unexpected error {error:?}"),
            }
        }
    }
}

#[test]
fn arithmetic_flags_and_zero_chain_match_avr_rules() {
    let mut cpu = Cpu::new(Profile::avre());
    let mut program = Program::new();
    let mut data = Data::new();
    let mut io = Io::new();
    let mut hooks = Hooks::new();
    cpu.set_register(16, 0xff);
    cpu.set_register(17, 1);
    program.words[0] = 0x0f01; // add r16,r17
    cpu.step(&mut program, &mut data, &mut io, &mut hooks)
        .unwrap();
    assert_eq!(cpu.register(16), 0);
    assert!(cpu.sreg() & FLAG_Z != 0);
    assert!(cpu.sreg() & FLAG_C != 0);
    program.words[0] = 0x4001; // sbci r16,1
    cpu.set_pc(0);
    cpu.set_sreg(FLAG_Z | FLAG_C);
    cpu.step(&mut program, &mut data, &mut io, &mut hooks)
        .unwrap();
    assert_eq!(cpu.register(16), 0xfe);
    assert!(cpu.sreg() & FLAG_Z == 0);
}

#[test]
fn all_address_modes_and_ramp_addresses_execute() {
    let mut cpu = Cpu::new(Profile::avre_plus());
    let mut program = Program::new();
    let mut data = Data::new();
    let mut io = Io::new();
    let mut hooks = Hooks::new();
    cpu.set_register(26, 0x00);
    cpu.set_register(27, 0x01);
    cpu.set_register(1, 0x11);
    data.bytes[0x100] = 0x22;
    for (word, mode) in [
        (0x901c, AddressMode::X),
        (0x901d, AddressMode::XPostIncrement),
        (0x901e, AddressMode::XPreDecrement),
        (0x8018, AddressMode::Y),
        (0x9019, AddressMode::YPostIncrement),
        (0x901a, AddressMode::YPreDecrement),
        (0x8010, AddressMode::Z),
        (0x9011, AddressMode::ZPostIncrement),
        (0x9012, AddressMode::ZPreDecrement),
        (0xac1f, AddressMode::YDisplacement(63)),
        (0xac17, AddressMode::ZDisplacement(63)),
    ] {
        let decoded = decode(word, Profile::avre_plus()).unwrap();
        assert_eq!(decoded.fields.address_mode, Some(mode), "word {word:04x}");
    }
    cpu.set_ramp_x(1);
    cpu.set_register(26, 0);
    cpu.set_register(27, 0);
    data.bytes[0] = 0x33;
    run(
        0x901c,
        Profile::avre_plus(),
        &mut cpu,
        &mut program,
        &mut data,
        &mut io,
        &mut hooks,
    );
    assert_eq!(cpu.register(1), 0x33);

    cpu.set_ramp_x(0x12);
    cpu.set_register(26, 0xff);
    cpu.set_register(27, 0xff);
    data.bytes[0xffff] = 0x44;
    run(
        0x901d,
        Profile::avre_plus(),
        &mut cpu,
        &mut program,
        &mut data,
        &mut io,
        &mut hooks,
    );
    assert_eq!(cpu.register(1), 0x44);
    assert_eq!(cpu.ramp_x(), 0x13);
}

#[test]
fn branches_use_pc_plus_one_and_com_preserves_half_carry() {
    let mut cpu = Cpu::new(Profile::avre());
    let mut program = Program::new();
    let mut data = Data::new();
    let mut io = Io::new();
    let mut hooks = Hooks::new();

    cpu.set_sreg(FLAG_C);
    run(
        0xf008,
        Profile::avre(),
        &mut cpu,
        &mut program,
        &mut data,
        &mut io,
        &mut hooks,
    );
    assert_eq!(cpu.pc(), 2);
    assert_eq!(cpu.total_cycles(), 2);

    cpu.set_pc(0);
    cpu.set_register(0, 0);
    cpu.set_sreg(FLAG_H);
    run(
        0x9400,
        Profile::avre(),
        &mut cpu,
        &mut program,
        &mut data,
        &mut io,
        &mut hooks,
    );
    assert_eq!(cpu.register(0), 0xff);
    assert_eq!(cpu.sreg() & (FLAG_H | FLAG_C), FLAG_H | FLAG_C);
}

#[test]
fn skips_use_the_next_instruction_word_length() {
    let mut cpu = Cpu::new(Profile::avre());
    let mut program = Program::new();
    let mut data = Data::new();
    let mut io = Io::new();
    let mut hooks = Hooks::new();
    cpu.set_register(1, 0);
    cpu.set_register(2, 0);
    program.words[0] = 0x1012;
    program.words[1] = 0x0000; // cpse, nop
    let result = cpu
        .step(&mut program, &mut data, &mut io, &mut hooks)
        .unwrap();
    assert_eq!(result.event, StepEvent::Skipped { words: 1 });
    assert_eq!(cpu.pc(), 2);
    cpu.set_pc(0);
    program.words[0] = 0x1012;
    program.words[1] = 0x9000;
    program.words[2] = 0x0040; // cpse, lds
    let result = cpu
        .step(&mut program, &mut data, &mut io, &mut hooks)
        .unwrap();
    assert_eq!(result.event, StepEvent::Skipped { words: 2 });
    assert_eq!(cpu.pc(), 3);
}

#[test]
fn stack_boundaries_return_widths_and_interrupts() {
    let mut cpu = Cpu::new(Profile::avre_plus());
    let mut program = Program::new();
    let mut data = Data::new();
    let mut io = Io::new();
    let mut hooks = Hooks::new();
    cpu.set_sp(0x100);
    cpu.set_pc(0x3ffffe);
    cpu.set_sreg(FLAG_I);
    let interrupt = cpu.interrupt_entry(&mut data, &mut io, 0x10);
    assert!(interrupt.accepted);
    assert_eq!(cpu.pc(), 0x10);
    assert_eq!(cpu.sp(), 0xfd);
    assert_eq!(cpu.sreg() & FLAG_I, 0);
    program.words[0] = 0x9518;
    cpu.set_pc(0);
    cpu.set_sp(0xfd);
    cpu.step(&mut program, &mut data, &mut io, &mut hooks)
        .unwrap();
    assert_eq!(cpu.pc(), 0x3ffffe);
    assert!(cpu.sreg() & FLAG_I != 0);
}

#[test]
fn hooks_and_illegal_words_are_visible() {
    let mut cpu = Cpu::new(Profile::avre_plus());
    let mut program = Program::new();
    let mut data = Data::new();
    let mut io = Io::new();
    let mut hooks = Hooks::new();
    program.words[0] = 0xffff;
    assert!(cpu
        .step(&mut program, &mut data, &mut io, &mut hooks)
        .is_err());
    let _ = run(
        0x95e8,
        Profile::avre_plus(),
        &mut cpu,
        &mut program,
        &mut data,
        &mut io,
        &mut hooks,
    );
    assert_eq!(hooks.spm, Some(0));
    run(
        0x9588,
        Profile::avre_plus(),
        &mut cpu,
        &mut program,
        &mut data,
        &mut io,
        &mut hooks,
    );
    assert!(hooks.sleep);
    cpu.set_sreg(FLAG_I);
    let interrupt = cpu.interrupt_entry(&mut data, &mut io, 0x20);
    assert!(interrupt.accepted);
    assert!(!cpu.sleeping());
    cpu.wake();
    run(
        0x9598,
        Profile::avre_plus(),
        &mut cpu,
        &mut program,
        &mut data,
        &mut io,
        &mut hooks,
    );
    assert!(hooks.broke);
    cpu.clear_break();
    run(
        0x95a8,
        Profile::avre_plus(),
        &mut cpu,
        &mut program,
        &mut data,
        &mut io,
        &mut hooks,
    );
    assert!(hooks.wdr);
}

#[test]
fn opcode_inventory_has_a_classified_form_on_every_profile() {
    let forms = [
        (OpcodeKind::Nop, 0x0000),
        (OpcodeKind::Add, 0x0c12),
        (OpcodeKind::Lsl, 0x0c11),
        (OpcodeKind::Adc, 0x1c12),
        (OpcodeKind::Rol, 0x1c11),
        (OpcodeKind::Adiw, 0x9600),
        (OpcodeKind::Sub, 0x1812),
        (OpcodeKind::Subi, 0x5001),
        (OpcodeKind::Sbc, 0x0812),
        (OpcodeKind::Sbci, 0x4001),
        (OpcodeKind::Sbiw, 0x9700),
        (OpcodeKind::And, 0x2012),
        (OpcodeKind::Andi, 0x7001),
        (OpcodeKind::Or, 0x2812),
        (OpcodeKind::Ori, 0x6001),
        (OpcodeKind::Eor, 0x2412),
        (OpcodeKind::Com, 0x9410),
        (OpcodeKind::Neg, 0x9411),
        (OpcodeKind::Inc, 0x9413),
        (OpcodeKind::Dec, 0x941a),
        (OpcodeKind::Asr, 0x9415),
        (OpcodeKind::Lsr, 0x9416),
        (OpcodeKind::Ror, 0x9417),
        (OpcodeKind::Swap, 0x9412),
        (OpcodeKind::Mov, 0x2c12),
        (OpcodeKind::Movw, 0x0112),
        (OpcodeKind::Mul, 0x9c12),
        (OpcodeKind::Muls, 0x0201),
        (OpcodeKind::Mulsu, 0x0301),
        (OpcodeKind::Fmul, 0x0309),
        (OpcodeKind::Fmuls, 0x0381),
        (OpcodeKind::Fmulsu, 0x0389),
        (OpcodeKind::Cp, 0x1412),
        (OpcodeKind::Cpc, 0x0412),
        (OpcodeKind::Cpi, 0x3001),
        (OpcodeKind::Cpse, 0x1012),
        (OpcodeKind::Ldi, 0xe001),
        (OpcodeKind::In, 0xb011),
        (OpcodeKind::Out, 0xb811),
        (OpcodeKind::Sbi, 0x9a01),
        (OpcodeKind::Cbi, 0x9801),
        (OpcodeKind::Sbic, 0x9901),
        (OpcodeKind::Sbis, 0x9b01),
        (OpcodeKind::Bld, 0xf811),
        (OpcodeKind::Bst, 0xfa11),
        (OpcodeKind::Bclr, 0x9488),
        (OpcodeKind::Bset, 0x9408),
        (OpcodeKind::Brbs, 0xf001),
        (OpcodeKind::Brbc, 0xf401),
        (OpcodeKind::Rjmp, 0xc000),
        (OpcodeKind::Rcall, 0xd000),
        (OpcodeKind::Jmp, 0x940c),
        (OpcodeKind::Call, 0x940e),
        (OpcodeKind::Ijmp, 0x9409),
        (OpcodeKind::Icall, 0x9509),
        (OpcodeKind::Eijmp, 0x9419),
        (OpcodeKind::Eicall, 0x9519),
        (OpcodeKind::Ret, 0x9508),
        (OpcodeKind::Reti, 0x9518),
        (OpcodeKind::Ld, 0x8010),
        (OpcodeKind::St, 0x8210),
        (OpcodeKind::Lds, 0x9000),
        (OpcodeKind::Sts, 0x9200),
        (OpcodeKind::Lpm, 0x95c8),
        (OpcodeKind::Elpm, 0x95d8),
        (OpcodeKind::Spm, 0x95e8),
        (OpcodeKind::Xch, 0x9204),
        (OpcodeKind::Las, 0x9205),
        (OpcodeKind::Lac, 0x9206),
        (OpcodeKind::Lat, 0x9207),
        (OpcodeKind::Push, 0x920f),
        (OpcodeKind::Pop, 0x900f),
        (OpcodeKind::Sleep, 0x9588),
        (OpcodeKind::Break, 0x9598),
        (OpcodeKind::Wdr, 0x95a8),
        (OpcodeKind::Des, 0x940b),
        (OpcodeKind::Sbrc, 0xfc01),
        (OpcodeKind::Sbrs, 0xfe01),
    ];
    assert_eq!(forms.len(), avr_emulator::OPCODE_INVENTORY.len());
    for profile in [
        Profile::avr(),
        Profile::avre(),
        Profile::avre_plus(),
        Profile::avrxm(),
        Profile::avrxt(),
    ] {
        for &(kind, word) in &forms {
            match decode(word, profile) {
                Ok(decoded) => assert_eq!(decoded.kind, kind, "{profile:?} word {word:04x}"),
                Err(avr_emulator::DecodeError::Unsupported {
                    kind: unsupported, ..
                }) => assert_eq!(unsupported, kind),
                Err(error) => panic!("missing classification for {profile:?} {kind:?}: {error:?}"),
            }
        }
    }
}

#[test]
fn adiw_movw_and_unary_execution_use_decoded_fields() {
    let mut cpu = Cpu::new(Profile::avre_plus());
    let mut program = Program::new();
    let mut data = Data::new();
    let mut io = Io::new();
    let mut hooks = Hooks::new();
    cpu.set_register(24, 0xff);
    cpu.set_register(25, 0x00);
    run(
        0x9601,
        Profile::avre_plus(),
        &mut cpu,
        &mut program,
        &mut data,
        &mut io,
        &mut hooks,
    );
    assert_eq!((cpu.register(25), cpu.register(24)), (1, 0));
    cpu.set_register(4, 0x12);
    cpu.set_register(5, 0x34);
    run(
        0x0112,
        Profile::avre_plus(),
        &mut cpu,
        &mut program,
        &mut data,
        &mut io,
        &mut hooks,
    );
    assert_eq!((cpu.register(2), cpu.register(3)), (0x12, 0x34));
    cpu.set_register(1, 0);
    run(
        0x9413,
        Profile::avre_plus(),
        &mut cpu,
        &mut program,
        &mut data,
        &mut io,
        &mut hooks,
    );
    assert_eq!(cpu.register(1), 1);
}

#[test]
fn profiles_gate_extended_instructions_and_avrrc() {
    assert!(decode(0x9419, Profile::avre()).is_err());
    assert!(decode(0x9419, Profile::avrxm()).is_ok());
    assert!(decode(0x9214, Profile::avrxm()).is_ok());
    assert!(decode(0x9214, Profile::avre()).is_err());
    assert!(decode(0x94fb, Profile::avrxt()).is_err());
    assert!(decode(0x94fb, Profile::avrxm()).is_ok());
    assert!(decode(0xa001, Profile::avrrc()).is_err());
}

#[test]
fn explicit_lpm_elpm_forms_and_undefined_post_increment_are_handled() {
    for (word, kind, rd) in [
        (0x9004, OpcodeKind::Lpm, 0),
        (0x9005, OpcodeKind::Lpm, 0),
        (0x9006, OpcodeKind::Elpm, 0),
        (0x9007, OpcodeKind::Elpm, 0),
        (0x91e7, OpcodeKind::Elpm, 30),
    ] {
        let decoded = decode(word, Profile::avre_plus()).unwrap();
        assert_eq!(decoded.kind, kind, "word {word:04x}");
        assert_eq!(decoded.fields.rd, rd, "word {word:04x}");
    }
    assert!(decode(0x9004, Profile::avr()).is_err());
    assert!(decode(0x9006, Profile::avre()).is_err());

    let mut cpu = Cpu::new(Profile::avre_plus());
    let mut program = Program::new();
    let mut data = Data::new();
    let mut io = Io::new();
    let mut hooks = Hooks::new();
    program.words[0] = 0x91e7;
    assert!(matches!(
        cpu.step(&mut program, &mut data, &mut io, &mut hooks),
        Err(avr_emulator::StepError::UndefinedOperand {
            word: 0x91e7,
            register: 30
        })
    ));
}

#[test]
fn des_is_pure_rust_and_round_indexed() {
    let a = avr_emulator::des_round(
        [1, 2, 3, 4, 5, 6, 7, 8],
        [9, 10, 11, 12, 13, 14, 15, 16],
        0,
        false,
    );
    let b = avr_emulator::des_round(
        [1, 2, 3, 4, 5, 6, 7, 8],
        [9, 10, 11, 12, 13, 14, 15, 16],
        1,
        false,
    );
    assert_ne!(a, b);
}

#[test]
fn subtraction_and_compare_set_zero_for_zero_results() {
    let mut cpu = Cpu::new(Profile::avre());
    let mut program = Program::new();
    let mut data = Data::new();
    let mut io = Io::new();
    let mut hooks = Hooks::new();

    for (word, register, value) in [(0x1811, 1, 0x55), (0x5001, 16, 1), (0x3001, 16, 1)] {
        cpu.set_register(register, value);
        cpu.set_sreg(0);
        program.words[0] = word;
        cpu.set_pc(0);
        cpu.step(&mut program, &mut data, &mut io, &mut hooks)
            .unwrap();
        assert_ne!(
            cpu.sreg() & FLAG_Z,
            0,
            "word {word:04x} sreg={:02x} register={:02x}",
            cpu.sreg(),
            cpu.register(register),
        );
    }

    cpu.set_register(16, 1);
    cpu.set_register(17, 1);
    cpu.set_sreg(0);
    program.words[0] = 0x1411;
    cpu.set_pc(0);
    cpu.step(&mut program, &mut data, &mut io, &mut hooks)
        .unwrap();
    assert_ne!(cpu.sreg() & FLAG_Z, 0);
}

#[test]
fn original_avr_supports_adiw_and_com_preserves_half_carry() {
    assert!(decode(0x9600, Profile::avre()).is_ok());

    let mut cpu = Cpu::new(Profile::avre());
    let mut program = Program::new();
    let mut data = Data::new();
    let mut io = Io::new();
    let mut hooks = Hooks::new();
    cpu.set_register(0, 0);
    cpu.set_sreg(FLAG_H);
    program.words[0] = 0x9400;
    cpu.step(&mut program, &mut data, &mut io, &mut hooks)
        .unwrap();
    assert_eq!(cpu.sreg() & FLAG_H, FLAG_H);
}

#[test]
fn ramp_x_extends_pointer_addresses_and_updates_on_wrap() {
    struct WideData {
        expected: u32,
        value: u8,
    }
    impl DataBus for WideData {
        fn read(&mut self, address: u32) -> u8 {
            if address == self.expected {
                self.value
            } else {
                0
            }
        }
        fn write(&mut self, _address: u32, _value: u8) {}
    }

    let mut cpu = Cpu::new(Profile::avre_plus());
    let mut program = Program::new();
    let mut data = WideData {
        expected: 0x10000,
        value: 0x5a,
    };
    let mut io = Io::new();
    let mut hooks = Hooks::new();
    cpu.set_ramp_x(1);
    cpu.set_register(26, 0);
    cpu.set_register(27, 0);
    program.words[0] = 0x901c;
    cpu.step(&mut program, &mut data, &mut io, &mut hooks)
        .unwrap();
    assert_eq!(cpu.register(1), 0x5a);

    cpu.set_ramp_x(0x12);
    cpu.set_register(26, 0xff);
    cpu.set_register(27, 0xff);
    data.expected = 0x12ffff;
    data.value = 0xa5;
    program.words[0] = 0x901d;
    cpu.set_pc(0);
    cpu.step(&mut program, &mut data, &mut io, &mut hooks)
        .unwrap();
    assert_eq!(cpu.register(1), 0xa5);
    assert_eq!(cpu.ramp_x(), 0x13);
}
