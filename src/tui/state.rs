use crate::pb;

pub struct AppState {
    // Login fields
    pub refresh_token: String,
    pub api_url: String,
    pub cookie_path: Option<String>,
    pub login_status: Option<String>,
    pub input_field: usize,
    pub field_edit_mode: bool,

    // Authenticated user (from Validate + readPeople)
    pub user_name: String,
    pub user_hash: String,
    pub user_grade: String,
    pub user_role: String,
    pub user_color: String,

    // Minga (from OnStartup)
    pub minga_name: String,
    pub minga_hash: String,

    // Stats (from GetStatsForStudent)
    pub student_stat: i64,

    // Schedule
    pub schedule_items: Vec<pb::student_schedule::ScheduleItem>,
    pub schedule_date: chrono::NaiveDate,

    // FlexTime
    pub flex_periods: Vec<pb::flex_time::MinimalFlexTimePeriod>,
    pub flex_activities: Vec<pb::flex_time::FlexTimeActivityInstance>,
    pub flex_period_id: Option<i64>,
    pub registration_count: usize,

    // Hall pass
    pub hall_pass_types: Vec<pb::hall_pass::HallPassType>,
    pub hall_pass_grantors: Vec<pb::hall_pass::HallPassGrantor>,
    pub hall_pass_active: Vec<pb::hall_pass::ActiveHallPass>,
    pub hall_pass_selecting_grantor: bool,
    pub hall_pass_selected_type: Option<pb::hall_pass::HallPassType>,

    // Notifications
    pub notifications: Vec<pb::NotificationMsg>,

    // Navigation
    pub selected_index: usize,

    // Fuzzy filter (shared across all list views, cleared on tab switch)
    pub filter: String,
    pub filter_active: bool,
}

impl AppState {
    pub fn new() -> Self {
        Self {
            refresh_token: String::new(),
            api_url: "https://api.us.minga.io".into(),
            cookie_path: None,
            login_status: None,
            input_field: 0,
            field_edit_mode: false,
            user_name: String::new(),
            user_hash: String::new(),
            user_grade: String::new(),
            user_role: String::new(),
            user_color: String::new(),
            minga_name: String::new(),
            minga_hash: String::new(),
            student_stat: 0,
            schedule_items: Vec::new(),
            schedule_date: chrono::Local::now().date_naive(),
            flex_periods: Vec::new(),
            flex_activities: Vec::new(),
            flex_period_id: None,
            registration_count: 0,
            hall_pass_types: Vec::new(),
            hall_pass_grantors: Vec::new(),
            hall_pass_active: Vec::new(),
            hall_pass_selecting_grantor: false,
            hall_pass_selected_type: None,
            notifications: Vec::new(),
            selected_index: 0,
            filter: String::new(),
            filter_active: false,
        }
    }
}
