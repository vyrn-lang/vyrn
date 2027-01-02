use plain::Plain;
use shop_rules::{Failed, Line, Mixed, Parcel, ShopRules, Spot};

fn main() -> Result<(), Failed> {
    let mut shop = ShopRules::new()?;
    let lines = [Line { cents: 1250, count: 2 }, Line { cents: 5, count: 4 }];
    println!("{}", shop.total(&lines, 15)?);
    println!("{}", shop.total(&[], 0)?);

    // A rule that does not hold is an error, and the value goes on. So is a fault in a function.
    println!("{}", shop.total(&lines, 101).unwrap_err());
    println!("{}", shop.total(&[lines[0], Line { cents: 1, count: 0 }], 1).unwrap_err());
    println!("{}", shop.greet("").unwrap_err());
    println!("{}", shop.share(1.5).unwrap_err());
    println!("{}", ShopRules::new()?.at(&[1, 2, 3], 3).unwrap_err());
    println!("{}", ShopRules::new()?.divided(1, 0).unwrap_err());
    println!("{}", shop.at(&[1, 2, 3], 2)?);

    // Each value has its own state.
    let mut other = ShopRules::new()?;
    println!("{} {}", shop.how_often()?, other.how_often()?);
    shop.forget()?;
    println!("{}", shop.how_often()?);

    println!("{}", shop.every(-1, 255, -300, 4_000_000_000, u64::MAX, 1.5, -0.25, true, -7, i64::MIN)?);
    println!("{} {} {} {}", shop.least()?, shop.most()?, shop.half(3.0)?, shop.not(true)?);
    println!("{}", shop.greet("Zoë")?);
    println!("{:?} {:?}", shop.first_word("  one two")?, shop.first_word(" ")?);
    println!("{}", shop.or_else(None, None, None)?);
    println!("{}", shop.or_else(Some("Ada"), Some(7), Some(2.5))?);
    println!("{:?} {:?}", shop.parse("42")?, shop.parse("x")?);
    println!("{:?} {:?}", shop.check(1)?, shop.check(-1)?);

    let mixed = Mixed { on: true, big: 1 << 40, half: 0.25, low: 9 };
    println!("{:?}", shop.turned(mixed)?);
    println!("{:?}", shop.turned_all(&[mixed, mixed])?.len());
    let parcel = Parcel { line: lines[0], spot: Spot { small: 3, share: 0.5, place: [1.0, 2.0, 3.0] }, r#type: 6 };
    println!("{}", shop.sent(parcel)? == parcel);
    let wrong = Parcel { spot: Spot { share: 2.0, ..parcel.spot }, ..parcel };
    println!("{}", shop.sent(wrong).unwrap_err());
    println!("{:?}", shop.spots(2)?);
    println!("{:?}", shop.doubled(&[3.0, 1.0, 2.0])?);
    println!("{:?} {:?}", shop.bytes_of("é\0")?, shop.bytes_of("")?);
    shop.say("printed")?;

    // The memory grows, and another thread takes the value over.
    let sum = std::thread::spawn(move || shop.large(1_000_000).map(|all| all.iter().sum::<i64>()));
    println!("{}", sum.join().unwrap()?);
    for _ in 0..50_000 {
        other.large(1000)?;
    }
    println!("{}", other.ticket()? != other.ticket()?);
    println!("{:?}", other);

    // A rule that fails before the function begins changes nothing, and its arguments are freed.
    let all = vec![1; 1000];
    other.fill(13)?;
    for _ in 0..50_000 {
        other.both(parcel, &all, "text", 0).unwrap_err();
    }
    println!("{} {}", other.both(parcel, &all, "text", 1)?, other.filled()?);
    // One that fails in the middle of a change takes the state with it, for this value alone.
    println!("{}", other.fill(30).unwrap_err());
    println!("{}", other.fill(1).unwrap_err());
    println!("{}", other.large(40).unwrap_err());
    println!("{}", ShopRules::new()?.filled()?);
    // With no state, the value starts again, and what the call took is free.
    let mut plain = Plain::new().unwrap();
    for _ in 0..1000 {
        plain.up_to(30).unwrap_err();
    }
    println!("{} {:?}", plain.up_to(30).unwrap_err(), plain.up_to(3).unwrap());
    Ok(())
}
