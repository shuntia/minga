//! High-level Minga API client.
//!
//! [`MingaClient`] wraps the gRPC-web transport, manages authentication
//! (Firebase + minga custom tokens), and exposes typed methods for every
//! minga gRPC service.

use std::path::Path;
use std::sync::Arc;

use prost::Message;
use tracing::{debug, warn};
use tokio::sync::Mutex;

use crate::auth::{FirebaseAuth, FirebaseToken};
use crate::config::MingaConfig;
use crate::error::{Error, Result};
use crate::pb;
use crate::transport::GrpcWebTransport;

/// Main client for the Minga API.
///
/// Authentication uses Firebase Identity Platform. The user authenticates
/// via Google Sign-In (or email/password on some accounts), which produces
/// a Firebase ID token (JWT). This token is sent as the `token` header on
/// every gRPC call. A refresh token allows obtaining fresh ID tokens.
pub struct MingaClient {
    transport: GrpcWebTransport,
    auth: FirebaseAuth,
    firebase_token: Arc<Mutex<Option<FirebaseToken>>>,
}

impl MingaClient {
    /// Create a new client with the given API gateway URL.
    pub fn new(api_url: impl Into<String>) -> Self {
        Self::from_config(&MingaConfig::new(api_url))
    }

    /// Create a client from a [`MingaConfig`].
    pub fn from_config(config: &MingaConfig) -> Self {
        let transport = match &config.cookie_path {
            Some(path) => GrpcWebTransport::with_cookies(&config.api_url, path),
            None => GrpcWebTransport::new(&config.api_url),
        };
        let http_client = transport.get_client().clone();
        let auth = FirebaseAuth::new(http_client, &config.firebase_api_key);

        Self {
            transport,
            auth,
            firebase_token: Arc::new(Mutex::new(None)),
        }
    }

    /// Create a client that sends Cloudflare cookies with every request.
    pub fn with_cookies(api_url: impl Into<String>, cookie_path: impl AsRef<Path>) -> Self {
        let transport = GrpcWebTransport::with_cookies(api_url, cookie_path);
        let http_client = transport.get_client().clone();
        let auth = FirebaseAuth::new(http_client, "AIzaSyCQqKlvDCuwg3JpH9rirZBcFsC608vp1qg");

        Self {
            transport,
            auth,
            firebase_token: Arc::new(Mutex::new(None)),
        }
    }

    /// Access the underlying `GrpcWebTransport`.
    pub fn transport(&self) -> &GrpcWebTransport {
        &self.transport
    }

    // ── auth helpers ─────────────────────────────────────────────────────

    /// Authenticate using a Firebase refresh token. Exchanges it for an ID
    /// token (JWT) which is then sent as the `token` header on all gRPC calls.
    pub async fn login_with_refresh_token(&self, refresh_token: &str) -> Result<FirebaseToken> {
        let fb = self.auth.refresh_token(refresh_token).await?;
        let token = fb.clone();
        *self.firebase_token.lock().await = Some(token);
        Ok(fb)
    }

    /// Directly set a Firebase ID token for use in all subsequent gRPC calls.
    pub async fn set_id_token(&self, id_token: &str) -> Result<FirebaseToken> {
        let fb = FirebaseToken {
            id_token: id_token.to_string(),
            refresh_token: String::new(),
            local_id: String::new(),
            expires_at: chrono::Utc::now(),
        };
        *self.firebase_token.lock().await = Some(fb.clone());
        Ok(fb)
    }

    /// Call `LoginManager/Validate` to verify the Firebase ID token and
    /// retrieve account info. Must be called after setting a token.
    pub async fn validate(&self) -> Result<pb::LoginValidationResponse> {
        let token = self.ensure_token().await?;

        // The Validate request body is just the identity_token (field 1)
        // We send a LoginValidationRequest with identity_token populated
        let req = pb::LoginValidationRequest {
            identity_token: token.clone(),
            ..Default::default()
        };
        let payload = Message::encode_to_vec(&req);
        let data = self
            .transport
            .unary_call("LoginManager", "Validate", &payload, Some(&token))
            .await?;
        let resp = pb::LoginValidationResponse::decode(&*data)
            .map_err(|e| Error::ProtoDecode(e.to_string()))?;
        Ok(resp)
    }

    /// Return the current Firebase ID token, refreshing if expired.
    pub async fn ensure_token(&self) -> Result<String> {
        let refresh = {
            let fb = self.firebase_token.lock().await;
            match fb.as_ref() {
                Some(fb) if !fb.is_expired() => return Ok(fb.id_token.clone()),
                Some(fb) if !fb.refresh_token.is_empty() => Some(fb.refresh_token.clone()),
                _ => None,
            }
        }; // lock released here before the async call
        if let Some(refresh) = refresh {
            let new = self.auth.refresh_token(&refresh).await?;
            let id = new.id_token.clone();
            *self.firebase_token.lock().await = Some(new);
            return Ok(id);
        }
        Err(Error::NotAuthenticated)
    }

    /// Raw unary call with automatic auth header injection and 403 retry.
    pub async fn call(
        &self,
        service: &str,
        method: &str,
        payload: &[u8],
    ) -> Result<Vec<u8>> {
        debug!(service, method, len = payload.len(), "gRPC call");
        let token = self.ensure_token().await?;
        let result = self
            .transport
            .unary_call(service, method, payload, Some(&token))
            .await;

        match &result {
            Ok(data) => debug!(service, method, len = data.len(), "gRPC ok"),
            Err(e) => warn!(service, method, error = %e, "gRPC error"),
        }

        match result {
            Ok(data) => Ok(data),
            Err(Error::Grpc { status: 403, .. }) => {
                // Retry with fresh token
                let fb = self.firebase_token.lock().await;
                let refresh = fb.as_ref()
                    .filter(|f| !f.refresh_token.is_empty())
                    .map(|f| f.refresh_token.clone());
                drop(fb);
                if let Some(rt) = refresh {
                    let new = self.auth.refresh_token(&rt).await?;
                    let id = new.id_token.clone();
                    *self.firebase_token.lock().await = Some(new);
                    self.transport
                        .unary_call(service, method, payload, Some(&id))
                        .await
                } else {
                    result
                }
            }
            Err(e) => Err(e),
        }
    }

    /// Typed unary call: serializes the request, sends it, deserializes the
    /// response.
    pub async fn call_typed<Req: Message, Res: Message + Default>(
        &self,
        service: &str,
        method: &str,
        request: &Req,
    ) -> Result<Res> {
        let payload = Message::encode_to_vec(request);
        let data = self.call(service, method, &payload).await?;
        Ok(Res::decode(&*data).map_err(|e| Error::ProtoDecode(e.to_string()))?)
    }

    // ══════════════════════════════════════════════════════════════════════
    //  LoginManager
    // ══════════════════════════════════════════════════════════════════════

    /// Login with a Firebase ID token directly.
    /// Calls `LoginManager/Validate` to verify and retrieve account info.
    /// This is the primary auth method used by the minga web app.
    pub async fn login_with_id_token(&self, id_token: &str) -> Result<pb::LoginValidationResponse> {
        self.set_id_token(id_token).await?;
        self.validate().await
    }

    /// Log out (invalidates the current gRPC session).
    pub async fn logout(&self) -> Result<pb::LogoutResponse> {
        let req = pb::LogoutRequest {};
        self.call_typed("LoginManager", "Logout", &req).await
    }

    /// Create a new account in the minga.
    pub async fn create_account(
        &self,
        request: &pb::CreateAccountRequest,
    ) -> Result<pb::CreateAccountResponse> {
        self.call_typed("LoginManager", "CreateAccount", request)
            .await
    }

    /// Start a password-reset flow for the given email.
    pub async fn forgot_password(
        &self,
        email: &str,
    ) -> Result<pb::ForgotPasswordResponse> {
        let req = pb::ForgotPasswordRequest {
            email: email.to_string(),
        };
        self.call_typed("LoginManager", "ForgotPassword", &req)
            .await
    }

    /// Complete a password reset with a token from the forgot-password email.
    pub async fn reset_password(
        &self,
        email: &str,
        reset_token: &str,
        new_password: &str,
    ) -> Result<pb::ResetPasswordResponse> {
        let req = pb::ResetPasswordRequest {
            email: email.to_string(),
            reset_token: reset_token.to_string(),
            new_password: new_password.to_string(),
        };
        self.call_typed("LoginManager", "ResetPassword", &req)
            .await
    }

    /// Internal service login with an API key.
    pub async fn internal_service_login(
        &self,
        api_key: &str,
    ) -> Result<pb::InternalServiceLoginResponse> {
        let req = pb::InternalServiceLoginRequest {
            api_key: api_key.to_string(),
        };
        self.call_typed("LoginManager", "InternalServiceLogin", &req)
            .await
    }

    // ══════════════════════════════════════════════════════════════════════
    //  MingaManager
    // ══════════════════════════════════════════════════════════════════════

    /// Call `LoginManager/OnStartup` to get the accessible minga list.
    /// The first entry in `minga_list.items` is the user's primary school.
    pub async fn on_startup(&self) -> Result<pb::OnStartupResponse> {
        let req = pb::OnStartupRequest {};
        self.call_typed("LoginManager", "OnStartup", &req).await
    }

    /// Read the current user's minga info.
    pub async fn read_user_minga(&self) -> Result<pb::ReadUserMingaResponse> {
        let req = pb::ReadUserMingaRequest {};
        self.call_typed("MingaManager", "ReadUserMinga", &req)
            .await
    }

    /// Get settings for a specific minga.
    pub async fn get_minga_settings(
        &self,
        hash: &str,
    ) -> Result<pb::GetMingaSettingsResponse> {
        let req = pb::GetMingaSettingsRequest {
            hash: hash.to_string(),
        };
        self.call_typed("MingaManager", "GetMingaSettings", &req)
            .await
    }

    /// Update a single minga setting.
    pub async fn update_minga_setting(
        &self,
        hash: &str,
        name: &str,
        value: &str,
    ) -> Result<pb::UpdateMingaSettingResponse> {
        let req = pb::UpdateMingaSettingRequest {
            hash: hash.to_string(),
            name: name.to_string(),
            value: value.to_string(),
        };
        self.call_typed("MingaManager", "UpdateMingaSetting", &req)
            .await
    }

    /// Get the minga dashboard overview.
    pub async fn get_minga_dashboard(&self) -> Result<pb::GetMingaDashboardResponse> {
        let req = pb::GetMingaDashboardRequest {};
        self.call_typed("MingaManager", "GetMingaDashboard", &req)
            .await
    }

    // ══════════════════════════════════════════════════════════════════════
    //  PeopleCollection
    // ══════════════════════════════════════════════════════════════════════

    /// Get paginated people collection.
    pub async fn get_people_collection(
        &self,
        token: &str,
    ) -> Result<pb::GetPeopleCollectionResponse> {
        let req = pb::GetPeopleCollectionRequest {
            token: token.to_string(),
        };
        self.call_typed("PeopleCollection", "GetPeopleCollection", &req)
            .await
    }

    /// Search people by filter text.
    pub async fn search_people(
        &self,
        filter: &str,
    ) -> Result<pb::SearchPeopleCollectionResponse> {
        let req = pb::SearchPeopleCollectionRequest {
            filter: filter.to_string(),
        };
        self.call_typed("PeopleCollection", "SearchPeopleCollection", &req)
            .await
    }

    /// Get people by their role types.
    pub async fn get_people_by_roles(
        &self,
        roles: &[String],
    ) -> Result<pb::GetPeopleByRolesResponse> {
        let req = pb::GetPeopleByRolesRequest {
            role: roles.to_vec(),
            can_grant_hall_pass: false,
        };
        self.call_typed("PeopleCollection", "GetPeopleByRoles", &req)
            .await
    }

    /// Get a person by their hash.
    pub async fn get_person(&self, hash: &[String]) -> Result<pb::GetPersonResponse> {
        let req = pb::GetPersonRequest {
            hash: hash.to_vec(),
        };
        self.call_typed("PeopleCollection", "GetPerson", &req).await
    }

    // ══════════════════════════════════════════════════════════════════════
    //  PointsManager
    // ══════════════════════════════════════════════════════════════════════

    /// Add points to one or more people.
    pub async fn add_points(
        &self,
        person_hashes: &[String],
        amount: i32,
        reason: &str,
        minga_hash: &str,
    ) -> Result<pb::AddPointsResponse> {
        let req = pb::AddPointsRequest {
            person_hash: person_hashes.to_vec(),
            amount,
            reason: reason.to_string(),
            minga_hash: minga_hash.to_string(),
        };
        self.call_typed("PointsManager", "AddPoints", &req).await
    }

    /// Get a person's points summary.
    pub async fn get_points_summary(
        &self,
        person_hash: &str,
    ) -> Result<pb::GetProfilePointsSummaryResponse> {
        let req = pb::GetProfilePointsSummaryRequest {
            person_hash: person_hash.to_string(),
        };
        self.call_typed("PointsManager", "GetProfilePointsSummary", &req)
            .await
    }

    /// List available point rewards for a minga.
    pub async fn get_rewards(
        &self,
        minga_hash: &str,
    ) -> Result<pb::GetPointRewardsResponse> {
        let req = pb::GetPointRewardsRequest {
            minga_hash: minga_hash.to_string(),
        };
        self.call_typed("PointsManager", "GetPointRewards", &req)
            .await
    }

    /// Redeem points for a reward.
    pub async fn redeem_points(
        &self,
        person_hash: &str,
        reward_id: i32,
    ) -> Result<pb::RedeemPointsResponse> {
        let req = pb::RedeemPointsRequest {
            person_hash: person_hash.to_string(),
            reward_id,
        };
        self.call_typed("PointsManager", "RedeemPoints", &req).await
    }

    // ══════════════════════════════════════════════════════════════════════
    //  ProfileService
    // ══════════════════════════════════════════════════════════════════════

    /// Read the current user's profile.
    pub async fn read_profile(&self) -> Result<pb::ReadProfileResponse> {
        use pb::ReadProfileRequest;
        let req = ReadProfileRequest {};
        self.call_typed("ProfileService", "readProfile", &req).await
    }

    /// Update a field on the current user's profile.
    pub async fn update_profile(
        &self,
        request: &pb::UpdateProfileRequest,
    ) -> Result<pb::UpdateProfileResponse> {
        self.call_typed("ProfileService", "updateProfile", request)
            .await
    }

    // ══════════════════════════════════════════════════════════════════════
    //  ContentFeed
    // ══════════════════════════════════════════════════════════════════════

    /// Get the content feed.
    pub async fn get_content_feed(
        &self,
        request: &pb::GetContentFeedRequest,
    ) -> Result<pb::GetContentFeedResponse> {
        self.call_typed("ContentFeed", "getContentFeed", request)
            .await
    }

    // ══════════════════════════════════════════════════════════════════════
    //  PostManager
    // ══════════════════════════════════════════════════════════════════════

    /// Like a content post.
    pub async fn like_post(&self, post_hash: &str) -> Result<pb::LikePostResponse> {
        let req = pb::LikePostRequest {
            post_hash: post_hash.to_string(),
        };
        self.call_typed("PostManager", "likePost", &req).await
    }

    /// Unlike a content post.
    pub async fn unlike_post(&self, post_hash: &str) -> Result<pb::UnlikePostResponse> {
        let req = pb::UnlikePostRequest {
            post_hash: post_hash.to_string(),
        };
        self.call_typed("PostManager", "unlikePost", &req).await
    }


    // ══════════════════════════════════════════════════════════════════════
    //  NotificationManager
    // ══════════════════════════════════════════════════════════════════════

    /// Send a broadcast notification.
    pub async fn send_broadcast(
        &self,
        request: &pb::SendBroadcastRequest,
    ) -> Result<pb::SendBroadcastResponse> {
        self.call_typed("NotificationManager", "sendBroadcast", request)
            .await
    }

    /// Get unviewed notification count.
    pub async fn load_unviewed_notifications(
        &self,
    ) -> Result<pb::LoadUnviewedNotificationsResponse> {
        let req = pb::LoadUnviewedNotificationsRequest {};
        self.call_typed(
            "NotificationManager",
            "LoadUnviewedNotifications",
            &req,
        )
        .await
    }

    /// Mark notifications as viewed.
    pub async fn mark_viewed(
        &self,
        notification_ids: &[i32],
    ) -> Result<pb::MarkViewedResponse> {
        let req = pb::MarkViewedRequest {
            notification_id: notification_ids.to_vec(),
        };
        self.call_typed("NotificationManager", "MarkViewed", &req)
            .await
    }

    // ══════════════════════════════════════════════════════════════════════
    //  CheckinManager
    // ══════════════════════════════════════════════════════════════════════

    /// Check in a person.
    pub async fn checkin(
        &self,
        request: &pb::CheckinRequest,
    ) -> Result<pb::CheckinResponse> {
        self.call_typed("CheckinManager", "Checkin", request).await
    }

    /// Check out a person.
    pub async fn checkout(
        &self,
        request: &pb::CheckoutRequest,
    ) -> Result<pb::CheckoutResponse> {
        self.call_typed("CheckinManager", "Checkout", request).await
    }

    // ══════════════════════════════════════════════════════════════════════
    //  Event (FeedEventManager)
    // ══════════════════════════════════════════════════════════════════════

    /// Create an event.
    pub async fn create_event(
        &self,
        request: &pb::CreateEventRequest,
    ) -> Result<pb::CreateEventResponse> {
        self.call_typed("FeedEventManager", "create", request).await
    }

    /// Get events.
    pub async fn get_events(
        &self,
        request: &pb::GetEventsRequest,
    ) -> Result<pb::GetEventsResponse> {
        self.call_typed("FeedEventManager", "GetEvents", request)
            .await
    }

    // ══════════════════════════════════════════════════════════════════════
    //  RegistrationManager
    // ══════════════════════════════════════════════════════════════════════

    // ══════════════════════════════════════════════════════════════════════
    //  PeopleManager — detailed profile
    // ══════════════════════════════════════════════════════════════════════

    /// Read the detailed profile for a person (grade, role, color, parents).
    /// Sends field 2=1 to request the full detail view.
    pub async fn read_person_detail(
        &self,
        person_hash: &str,
    ) -> Result<pb::ReadPersonDetailResponse> {
        let req = pb::ReadPersonDetailRequest {
            person_hash: person_hash.to_string(),
            include_details: 1,
        };
        self.call_typed("PeopleManager", "readPeople", &req).await
    }

    // ══════════════════════════════════════════════════════════════════════
    //  minga.student_schedule.StudentScheduleManager
    // ══════════════════════════════════════════════════════════════════════

    /// Get the class schedule for a person on a given date.
    pub async fn get_student_schedule(
        &self,
        person_hash: &str,
        year: i32,
        month: i32,
        day: i32,
    ) -> Result<pb::student_schedule::GetStudentScheduleResponse> {
        let ts = pb::student_schedule::ScheduleTimestamp { year, month, day, extra: 1 };
        let req = pb::student_schedule::GetStudentScheduleRequest {
            person_hash: person_hash.to_string(),
            start_date: Some(ts.clone()),
            end_date: Some(ts),
        };
        self.call_typed(
            "minga.student_schedule.StudentScheduleManager",
            "GetStudentScheduleForRecipient",
            &req,
        )
        .await
    }

    // ══════════════════════════════════════════════════════════════════════
    //  NotificationManager — real endpoints
    // ══════════════════════════════════════════════════════════════════════

    /// Fetch the most recent notifications.
    pub async fn get_notifications(
        &self,
        limit: i32,
    ) -> Result<pb::GetNotificationsRealResponse> {
        let req = pb::GetNotificationsRealRequest {
            limit,
            filter: "all".into(),
        };
        self.call_typed("NotificationManager", "GetNotifications", &req).await
    }

    /// Mark all notifications as viewed (sends empty body).
    pub async fn mark_all_viewed(&self) -> Result<pb::MarkViewedAllResponse> {
        let req = pb::MarkViewedAllRequest {};
        self.call_typed("NotificationManager", "MarkViewed", &req).await
    }

    // ══════════════════════════════════════════════════════════════════════
    //  minga.hall_pass.HallPassManager
    // ══════════════════════════════════════════════════════════════════════

    /// Get the hall pass types configured for this minga.
    /// `show_to_student = true` filters to student-visible types.
    pub async fn get_hall_pass_types(
        &self,
        show_to_student: bool,
    ) -> Result<pb::hall_pass::GetMingaHallPassTypesResponse> {
        let req = pb::hall_pass::GetMingaHallPassTypesRequest {
            active: 1,
            show_to_student: if show_to_student { 1 } else { 0 },
        };
        self.call_typed("minga.hall_pass.HallPassManager", "GetMingaHallPassTypes", &req).await
    }

    /// Get staff/teachers who can grant hall passes.
    pub async fn get_hall_pass_grantors(
        &self,
    ) -> Result<pb::hall_pass::GetHallPassGrantorsResponse> {
        let req = pb::hall_pass::GetHallPassGrantorsRequest {
            role: vec![
                "TEACHER".into(), "STAFF".into(), "MANAGER".into(),
                "OWNER".into(), "DISTRICT_MANAGER".into(),
            ],
            can_grant: 1,
        };
        self.call_typed("PeopleCollection", "GetPeopleByRoles", &req).await
    }

    /// Create a hall pass for a student. The `student_hash` is the person UUID
    /// from `LoginManager/Validate`. Exact create schema is best-effort.
    pub async fn create_hall_pass(
        &self,
        type_id: i64,
        student_hash: &str,
    ) -> Result<pb::hall_pass::CreateHallPassResponse> {
        let req = pb::hall_pass::CreateHallPassRequest {
            type_id,
            student_hash: student_hash.to_string(),
        };
        self.call_typed("minga.hall_pass.HallPassManager", "CreateHallPass", &req).await
    }

    /// Get active hall passes for a person.
    pub async fn get_hall_passes_for_recipient(
        &self,
        person_hash: &str,
    ) -> Result<pb::hall_pass::GetHallPassesForRecipientResponse> {
        let req = pb::hall_pass::GetHallPassesForRecipientRequest {
            person_hash: person_hash.to_string(),
        };
        self.call_typed("minga.hall_pass.HallPassManager", "GetHallPassesForRecipient", &req).await
    }

    /// Register a person into a homeroom / program.
    pub async fn register(
        &self,
        request: &pb::RegisterRequest,
    ) -> Result<pb::RegisterResponse> {
        self.call_typed("RegistrationManager", "Register", request)
            .await
    }

    /// Get the current user's FlexTime registrations for today.
    /// The date timestamp's `extra` field encodes seconds-since-midnight.
    pub async fn get_my_registrations(
        &self,
        date: pb::flex_time::FlexTimestamp,
        person_hash: &str,
    ) -> Result<Vec<u8>> {
        use prost::Message;
        // Hand-encode: field1=date_msg, field2=date_msg, field3="flex", field4=person_hash
        let date_bytes = date.encode_to_vec();
        let mut body = Vec::new();
        body.push(0x0a); push_varint(&mut body, date_bytes.len()); body.extend_from_slice(&date_bytes);
        body.push(0x12); push_varint(&mut body, date_bytes.len()); body.extend_from_slice(&date_bytes);
        body.push(0x1a); body.push(4u8); body.extend_from_slice(b"flex");
        body.push(0x22); push_varint(&mut body, person_hash.len()); body.extend_from_slice(person_hash.as_bytes());
        self.call("registration.RegistrationManager", "GetMyRegistrations", &body).await
    }

    // ══════════════════════════════════════════════════════════════════════
    //  PeopleManager
    // ══════════════════════════════════════════════════════════════════════

    /// Create people in bulk.
    pub async fn create_people(
        &self,
        request: &pb::CreatePeopleRequest,
    ) -> Result<pb::CreatePeopleResponse> {
        self.call_typed("PeopleManager", "createPeople", request)
            .await
    }

    /// Read people.
    pub async fn read_people(
        &self,
        request: &pb::ReadPeopleRequest,
    ) -> Result<pb::ReadPeopleResponse> {
        self.call_typed("PeopleManager", "readPeople", request)
            .await
    }

    /// Update people in bulk.
    pub async fn update_people(
        &self,
        request: &pb::UpdatePeopleRequest,
    ) -> Result<pb::UpdatePeopleResponse> {
        self.call_typed("PeopleManager", "updatePeople", request)
            .await
    }

    // ══════════════════════════════════════════════════════════════════════
    //  PeopleAdminManager
    // ══════════════════════════════════════════════════════════════════════

    /// Admin: archive people in bulk.
    pub async fn archive_people_bulk(
        &self,
        request: &pb::ArchivePeopleBulkRequest,
    ) -> Result<pb::ArchivePeopleBulkResponse> {
        self.call_typed("PeopleAdminManager", "ArchivePeopleBulk", request)
            .await
    }

    /// Admin: delete people in bulk.
    pub async fn delete_people_bulk(
        &self,
        request: &pb::DeletePeopleBulkRequest,
    ) -> Result<pb::DeletePeopleBulkResponse> {
        self.call_typed("PeopleAdminManager", "DeletePeopleBulk", request)
            .await
    }

    /// Admin: resend PIN emails.
    pub async fn resend_pin_email(
        &self,
        person_hashes: &[String],
    ) -> Result<pb::ResendPinEmailResponse> {
        let req = pb::ResendPinEmailRequest {
            person_hash: person_hashes.to_vec(),
        };
        self.call_typed("PeopleAdminManager", "ResendPinEmail", &req)
            .await
    }

    // ══════════════════════════════════════════════════════════════════════
    //  MembershipListManager
    // ══════════════════════════════════════════════════════════════════════

    /// Get all membership lists for the current minga.
    pub async fn get_membership_lists(
        &self,
    ) -> Result<pb::GetMembershipListsResponse> {
        let req = pb::GetMembershipListsRequest {};
        self.call_typed("MembershipListManager", "GetMembershipLists", &req)
            .await
    }

    /// Add members to a membership list.
    pub async fn add_members_to_list(
        &self,
        list_id: i32,
        person_hashes: &[String],
    ) -> Result<pb::AddMembersToMembershipListResponse> {
        let req = pb::AddMembersToMembershipListRequest {
            list_id,
            person_hash: person_hashes.to_vec(),
        };
        self.call_typed(
            "MembershipListManager",
            "AddMembersToMembershipList",
            &req,
        )
        .await
    }

    // ══════════════════════════════════════════════════════════════════════
    //  UserListManager
    // ══════════════════════════════════════════════════════════════════════

    /// List all user lists.
    pub async fn list_user_lists(&self) -> Result<pb::ListUserListsResponse> {
        let req = pb::ListUserListsRequest {};
        self.call_typed("UserListManager", "ListUserLists", &req)
            .await
    }

    /// Create a new user list.
    pub async fn create_user_list(
        &self,
        name: &str,
    ) -> Result<pb::CreateUserListResponse> {
        let req = pb::CreateUserListRequest {
            name: name.to_string(),
        };
        self.call_typed("UserListManager", "CreateUserList", &req)
            .await
    }

    /// Add a member to a user list.
    pub async fn add_user_list_member(
        &self,
        list_id: i32,
        person_hash: &str,
    ) -> Result<pb::AddUserListMemberResponse> {
        let req = pb::AddUserListMemberRequest {
            list_id,
            person_hash: person_hash.to_string(),
        };
        self.call_typed("UserListManager", "AddUserListMember", &req)
            .await
    }

    // ══════════════════════════════════════════════════════════════════════
    //  PbisManager
    // ══════════════════════════════════════════════════════════════════════

    /// Get PBIS behavior types.
    pub async fn get_pbis_types(&self) -> Result<pb::GetPbisTypesResponse> {
        let req = pb::GetPbisTypesRequest {};
        self.call_typed("PbisManager", "GetTypes", &req).await
    }

    /// Create a new PBIS behavior.
    pub async fn create_pbis_behavior(
        &self,
        request: &pb::CreateBehaviorRequest,
    ) -> Result<pb::CreateBehaviorResponse> {
        self.call_typed("PbisManager", "CreateBehavior", request)
            .await
    }

    // ══════════════════════════════════════════════════════════════════════
    //  flex_time.FlexTimeManager
    // ══════════════════════════════════════════════════════════════════════

    /// List minimal flex-time periods for a date range (both dates inclusive).
    /// `extra` in each timestamp should be 1 for date-range queries.
    pub async fn list_minimal_flex_periods(
        &self,
        start: pb::flex_time::FlexTimestamp,
        end: pb::flex_time::FlexTimestamp,
    ) -> Result<pb::flex_time::ListMinimalFlexTimePeriodsResponse> {
        let req = pb::flex_time::ListMinimalFlexTimePeriodsRequest {
            start_date: Some(start),
            end_date: Some(end),
        };
        self.call_typed("flex_time.FlexTimeManager", "ListMinimalFlexTimePeriods", &req).await
    }

    /// List activity instances (rooms/classes to sign up for) for a period.
    pub async fn list_flex_activity_instances(
        &self,
        period_id: i64,
    ) -> Result<pb::flex_time::ListFlexTimeActivityInstancesResponse> {
        let req = pb::flex_time::ListFlexTimeActivityInstancesRequest { period_id };
        self.call_typed("flex_time.FlexTimeManager", "ListFlexTimeActivityInstances", &req).await
    }

    // ══════════════════════════════════════════════════════════════════════
    //  BellScheduleManager
    // ══════════════════════════════════════════════════════════════════════

    /// Get all bell schedules.
    pub async fn get_bell_schedules(&self) -> Result<pb::GetBellSchedulesResponse> {
        let req = pb::GetBellSchedulesRequest {};
        self.call_typed("BellScheduleManager", "GetBellSchedules", &req)
            .await
    }

    // ══════════════════════════════════════════════════════════════════════
    //  AutomationManager
    // ══════════════════════════════════════════════════════════════════════

    /// List all automations.
    pub async fn list_automations(&self) -> Result<pb::ListAutomationsResponse> {
        let req = pb::ListAutomationsRequest {};
        self.call_typed("AutomationManager", "ListAutomations", &req)
            .await
    }

    // ══════════════════════════════════════════════════════════════════════
    //  StatsReportManager
    // ══════════════════════════════════════════════════════════════════════

    /// Get a stats report.
    pub async fn get_report(
        &self,
        request: &pb::GetReportRequest,
    ) -> Result<pb::GetReportResponse> {
        self.call_typed("StatsReportManager", "GetReport", request)
            .await
    }

    // ══════════════════════════════════════════════════════════════════════
    //  ClassTypesService
    // ══════════════════════════════════════════════════════════════════════

    /// Get class types.
    pub async fn get_class_types(&self) -> Result<pb::GetClassTypesResponse> {
        let req = pb::GetClassTypesRequest {};
        self.call_typed("ClassTypesService", "GetClassTypes", &req)
            .await
    }

    // ══════════════════════════════════════════════════════════════════════
    //  SearchManager
    // ══════════════════════════════════════════════════════════════════════

    /// General search.
    pub async fn search(
        &self,
        query: &str,
    ) -> Result<pb::SearchResponse> {
        let req = pb::SearchRequest {
            query: query.to_string(),
            scope: String::new(),
            limit: 0,
        };
        self.call_typed("SearchManager", "search", &req).await
    }

    // ══════════════════════════════════════════════════════════════════════
    //  FeedbackService
    // ══════════════════════════════════════════════════════════════════════

    /// Send feedback.
    pub async fn send_feedback(
        &self,
        message: &str,
    ) -> Result<pb::SendFeedbackResponse> {
        let req = pb::SendFeedbackRequest {
            message: message.to_string(),
            category: String::new(),
            screenshot: String::new(),
        };
        self.call_typed("FeedbackService", "sendFeedback", &req)
            .await
    }

    // ══════════════════════════════════════════════════════════════════════
    //  AdminModerationManager
    // ══════════════════════════════════════════════════════════════════════

    /// Get moderation posts.
    pub async fn get_moderation_posts(
        &self,
    ) -> Result<pb::GetModerationPostsResponse> {
        let req = pb::GetModerationPostsRequest {
            limit: 50,
            page_token: String::new(),
        };
        self.call_typed(
            "AdminModerationManager",
            "GetModerationPosts",
            &req,
        )
        .await
    }

    // ══════════════════════════════════════════════════════════════════════
    //  DateRangePresetManager
    // ══════════════════════════════════════════════════════════════════════

    /// Get date-range presets.
    pub async fn get_date_range_presets(
        &self,
    ) -> Result<pb::GetDateRangePresetsResponse> {
        let req = pb::GetDateRangePresetsRequest {};
        self.call_typed("DateRangePresetManager", "GetDateRangePresets", &req)
            .await
    }

    // ══════════════════════════════════════════════════════════════════════
    //  AnalyticsClient
    // ══════════════════════════════════════════════════════════════════════

    /// Emit an analytics event.
    pub async fn emit_event(
        &self,
        request: &pb::EmitEventRequest,
    ) -> Result<pb::EmitEventResponse> {
        self.call_typed("AnalyticsClient", "serverEmitEvent", request)
            .await
    }
}

fn push_varint(buf: &mut Vec<u8>, mut v: usize) {
    loop {
        let byte = (v & 0x7F) as u8;
        v >>= 7;
        if v == 0 { buf.push(byte); break; } else { buf.push(byte | 0x80); }
    }
}
