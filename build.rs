fn main() -> Result<(), Box<dyn std::error::Error>> {
    let minga_protos = [
        "proto/common.proto",
        "proto/login.proto",
        "proto/minga.proto",
        "proto/people.proto",
        "proto/points.proto",
        "proto/extended.proto",
    ];
    prost_build::Config::new()
        .compile_protos(&minga_protos, &["proto/"])?;

    prost_build::Config::new()
        .compile_protos(&["proto/flex_time.proto"], &["proto/"])?;

    prost_build::Config::new()
        .compile_protos(&["proto/hall_pass.proto"], &["proto/"])?;

    prost_build::Config::new()
        .compile_protos(&["proto/schedule.proto"], &["proto/"])?;

    Ok(())
}
