include!(concat!(env!("OUT_DIR"), "/minga.rs"));

pub mod flex_time {
    include!(concat!(env!("OUT_DIR"), "/flex_time.rs"));
}

pub mod hall_pass {
    include!(concat!(env!("OUT_DIR"), "/hall_pass.rs"));
}

pub mod student_schedule {
    include!(concat!(env!("OUT_DIR"), "/minga.student_schedule.rs"));
}
