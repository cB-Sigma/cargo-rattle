// The wrappers that cargo-rattle wrote for the Rattle crate's exports.
include!(concat!(env!("OUT_DIR"), "/rattle/adder.rs"));

fn main() {
    println!("2 + 3 = {}", adder_add(2, 3));
    println!("u32::MAX + 7 saturates to {}", adder_add(u32::MAX, 7));
    // SAFETY: 40 + 2 fits in a u32, which is what the contract requires.
    println!("40 + 2 = {}", unsafe { adder_add_exact(40, 2) });
    // The checked wrapper tests the contract's `requires` itself, so it is safe to call.
    println!("40 + 2, checked = {:?}", adder_add_exact_checked(40, 2));
    println!("u32::MAX + 1, checked = {:?}", adder_add_exact_checked(u32::MAX, 1));

    let mut values = [1, 2, 3, u32::MAX];
    println!("sum of {values:?} = {}", adder_sum(&values));
    println!("sum of nothing = {}", adder_sum(&[]));
    adder_double_all(&mut values);
    println!("doubled = {values:?}");

    let mut stats = adder_stats(&values);
    println!("{stats:?}");
    adder_merge(&mut stats, &Stats { count: 1, sum: 100 });
    println!("merged = {stats:?}");
}
