unsafe extern "C" {
    safe fn adder_add(a: u32, b: u32) -> u32;
}

fn main() {
    println!("2 + 3 = {}", adder_add(2, 3));
    println!("u32::MAX + 7 saturates to {}", adder_add(u32::MAX, 7));
}
