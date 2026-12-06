//! Verify a new account with the 6-digit code from the sign-up email
//! POST /verify_code
use iso8601_timestamp::Timestamp;
use revolt_database::{
    is_verify_code,
    util::email::{normalise_email, validate_email},
    Database, EmailVerification, MFATicket, VERIFY_CODE_MAX_ATTEMPTS,
};
use revolt_models::v0;
use revolt_result::{create_error, Result};
use rocket::{serde::json::Json, State};

/// # Verify Sign-up Code
///
/// Verify a new account with the 6-digit code sent to its email.
///
/// A wrong code answers `InvalidVerificationCode` with the attempts left.
/// When none are left, or the code has expired, `attempts_left` is 0 and
/// a new code has to be requested through `/reverify`.
///
/// On success returns an authorised MFA ticket that can be used to log in.
#[openapi(tag = "Account")]
#[post("/verify_code", data = "<data>")]
pub async fn verify_code(
    db: &State<Database>,
    data: Json<v0::DataVerifyCode>,
) -> Result<Json<v0::ResponseVerify>> {
    let data = data.into_inner();
    let email = data.email.trim().to_string();
    let code: String = data.code.chars().filter(|c| c.is_ascii_digit()).collect();

    validate_email(&email)?;

    let void = || {
        Err(create_error!(InvalidVerificationCode { attempts_left: 0 }))
    };

    let Some(mut account) = db
        .fetch_account_by_normalised_email(&normalise_email(email))
        .await?
    else {
        return void();
    };

    match &mut account.verification {
        EmailVerification::Pending {
            token,
            expiry,
            attempts,
        } if is_verify_code(token) => {
            if *expiry < Timestamp::now_utc() || *attempts >= VERIFY_CODE_MAX_ATTEMPTS {
                return void();
            }

            if *token != code {
                *attempts += 1;
                let attempts_left = VERIFY_CODE_MAX_ATTEMPTS - *attempts;
                account.save(db).await?;
                return Err(create_error!(InvalidVerificationCode { attempts_left }));
            }
        }
        _ => return void(),
    }

    account.verification = EmailVerification::Verified;
    account.save(db).await?;

    let mut ticket = MFATicket::new(account.id.to_string(), false);
    ticket.authorised = true;
    ticket.save(db).await?;

    Ok(Json(v0::ResponseVerify::WithTicket {
        ticket: ticket.into(),
    }))
}

#[cfg(test)]
mod tests {
    use crate::{rocket, util::test::TestHarness};
    use iso8601_timestamp::{Duration, Timestamp};
    use revolt_database::EmailVerification;
    use revolt_models::v0;
    use revolt_result::{Error, ErrorType};
    use rocket::http::{ContentType, Status};

    async fn set_code(harness: &TestHarness, email: &str, code: &str, secs: i64) {
        let mut account = harness
            .db
            .fetch_account_by_normalised_email(email)
            .await
            .unwrap()
            .unwrap();

        account.verification = EmailVerification::Pending {
            token: code.into(),
            expiry: Timestamp::now_utc() + Duration::seconds(secs),
            attempts: 0,
        };

        account.save(&harness.db).await.unwrap();
    }

    async fn post(harness: &TestHarness, email: &str, code: &str) -> (Status, String) {
        let res = harness
            .client
            .post("/auth/account/verify_code")
            .header(ContentType::JSON)
            .body(json!({ "email": email, "code": code }).to_string())
            .dispatch()
            .await;

        (res.status(), res.into_string().await.unwrap_or_default())
    }

    fn attempts_left(body: &str) -> i32 {
        match serde_json::from_str::<Error>(body).unwrap().error_type {
            ErrorType::InvalidVerificationCode { attempts_left } => attempts_left,
            other => panic!("unexpected error {other:?}"),
        }
    }

    #[rocket::async_test]
    async fn success_and_login() {
        let harness = TestHarness::new().await;
        let (account, _, _) = harness.new_user().await;
        set_code(&harness, &account.email_normalised, "123456", 600).await;

        // Spaces and dashes pasted along with the code are ignored
        let (status, body) = post(&harness, &account.email, "123-456 ").await;
        assert_eq!(status, Status::Ok);

        let v0::ResponseVerify::WithTicket { ticket } =
            serde_json::from_str::<v0::ResponseVerify>(&body).unwrap()
        else {
            panic!("expected a ticket");
        };

        let res = harness
            .client
            .post("/auth/session/login")
            .header(ContentType::JSON)
            .body(json!({ "mfa_ticket": ticket.token }).to_string())
            .dispatch()
            .await;
        assert_eq!(res.status(), Status::Ok);

        // A used code can't be used again
        let (status, body) = post(&harness, &account.email, "123456").await;
        assert_eq!(status, Status::Unauthorized);
        assert_eq!(attempts_left(&body), 0);
    }

    #[rocket::async_test]
    async fn wrong_code_counts_down_then_voids() {
        let harness = TestHarness::new().await;
        let (account, _, _) = harness.new_user().await;
        set_code(&harness, &account.email_normalised, "123456", 600).await;

        for left in (0..5).rev() {
            let (status, body) = post(&harness, &account.email, "000000").await;
            assert_eq!(status, Status::Unauthorized);
            assert_eq!(attempts_left(&body), left);
        }

        // The right code no longer works once void
        let (status, body) = post(&harness, &account.email, "123456").await;
        assert_eq!(status, Status::Unauthorized);
        assert_eq!(attempts_left(&body), 0);
    }

    #[rocket::async_test]
    async fn expired_code() {
        let harness = TestHarness::new().await;
        let (account, _, _) = harness.new_user().await;
        set_code(&harness, &account.email_normalised, "123456", -1).await;

        let (status, body) = post(&harness, &account.email, "123456").await;
        assert_eq!(status, Status::Unauthorized);
        assert_eq!(attempts_left(&body), 0);
    }

    #[rocket::async_test]
    async fn codes_not_accepted_by_link_route() {
        let harness = TestHarness::new().await;
        let (account, _, _) = harness.new_user().await;
        set_code(&harness, &account.email_normalised, "123456", 600).await;

        let res = harness
            .client
            .post("/auth/account/verify/123456")
            .dispatch()
            .await;
        assert_eq!(res.status(), Status::Unauthorized);
    }

    #[rocket::async_test]
    async fn unknown_email() {
        let harness = TestHarness::new().await;
        let (status, body) = post(&harness, "nobody@smtp.test", "123456").await;
        assert_eq!(status, Status::Unauthorized);
        assert_eq!(attempts_left(&body), 0);
    }
}
