use crate::csr;

pub fn disable() {
    csr::clear::<{ csr::SSTATUS }>(1 << 1);
}

pub fn enable() {
    csr::set::<{ csr::SSTATUS }>(1 << 1);
}

pub fn init(trap: usize) {
    disable();
    csr::write::<{ csr::SIE }>(0);
    csr::write::<{ csr::STVEC }>(trap);
}

pub fn set_enable(source: u16, enable: bool) {
    let mask = 1 << source;
    if enable {
        csr::set::<{ csr::SIE }>(mask);
    } else {
        csr::clear::<{ csr::SIE }>(mask);
    }
}
