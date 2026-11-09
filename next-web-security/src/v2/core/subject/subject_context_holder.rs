use std::{cell::RefCell, future::Future, sync::Arc};

use super::Subject;

tokio::task_local! {
    static CURRENT_SUBJECT: RefCell<Arc<dyn Subject>>;
}

/// Runs a future with a subject bound to the current Tokio task.
///
/// The binding follows the future across `.await` points and is isolated from
/// concurrently running tasks.
pub async fn with_subject<F>(subject: Arc<dyn Subject>, future: F) -> F::Output
where
    F: Future,
{
    CURRENT_SUBJECT.scope(RefCell::new(subject), future).await
}

/// Returns the subject bound to the current task, if it has one.
pub fn current_subject() -> Option<Arc<dyn Subject>> {
    CURRENT_SUBJECT
        .try_with(|subject| Arc::clone(&subject.borrow()))
        .ok()
}

/// Replaces the identity of the current scope after login, logout, or run-as.
/// Returns whether a scope was active.
pub fn replace_current_subject(subject: Arc<dyn Subject>) -> bool {
    CURRENT_SUBJECT
        .try_with(|current| *current.borrow_mut() = subject)
        .is_ok()
}

#[cfg(all(test, not(feature = "web")))]
mod tests {
    use std::sync::Arc;

    use super::{current_subject, with_subject};
    use crate::core::{
        authc::username_password_token::UsernamePasswordToken,
        mgt::{
            default_security_manager::DefaultSecurityManager, security_manager::SecurityManager,
        },
        realm::simple_account_realm::{SimpleAccount, SimpleAccountRealm},
        subject::{Subject, support::default_subject_context::DefaultSubjectContext},
    };

    async fn logged_in_subject(
        manager: &Arc<dyn SecurityManager>,
        username: &str,
    ) -> Arc<dyn Subject> {
        let mut context = DefaultSubjectContext::default();
        context.set_security_manager(manager.clone());
        let mut subject = manager
            .create_subject(Arc::new(context))
            .await
            .expect("subject creation succeeds");
        subject
            .login(&UsernamePasswordToken::new(
                username.to_string(),
                "secret".to_string(),
                false,
                None,
            ))
            .await
            .expect("the account authenticates");
        Arc::from(subject)
    }

    #[tokio::test]
    async fn concurrent_tasks_keep_their_own_subject_across_awaits() {
        let mut realm = SimpleAccountRealm::with_name("test");
        realm.add_account(SimpleAccount::new("alice").with_password("secret"));
        realm.add_account(SimpleAccount::new("bob").with_password("secret"));
        let manager: Arc<dyn SecurityManager> = Arc::new(DefaultSecurityManager::from(realm));
        let alice = logged_in_subject(&manager, "alice").await;
        let bob = logged_in_subject(&manager, "bob").await;

        let alice_task = with_subject(alice, async {
            tokio::task::yield_now().await;
            current_subject()
                .expect("Alice is bound to this task")
                .get_principal()
                .await
                .expect("Alice has a principal")
                .to_string()
        });
        let bob_task = with_subject(bob, async {
            tokio::task::yield_now().await;
            current_subject()
                .expect("Bob is bound to this task")
                .get_principal()
                .await
                .expect("Bob has a principal")
                .to_string()
        });

        let (alice, bob) = tokio::join!(alice_task, bob_task);
        assert_eq!(alice, "alice");
        assert_eq!(bob, "bob");
        assert!(current_subject().is_none());
    }
}

#[cfg(all(test, feature = "web"))]
mod web_tests {
    use std::sync::Arc;

    use next_web_core::any::AnyValue;

    use super::{current_subject, with_subject};
    use crate::{
        core::subject::{
            Subject, principal_collection::PrincipalCollection,
            simple_principal_collection::SimplePrincipalCollection,
        },
        web::{
            mgt::{
                default_web_security_manager::DefaultWebSecurityManager,
                web_security_manager::WebSecurityManager,
            },
            subject::support::web_delegating_subject::WebDelegatingSubject,
        },
    };

    fn subject(username: &str) -> Arc<dyn Subject> {
        let principals: Arc<dyn PrincipalCollection> = Arc::new(SimplePrincipalCollection::new(
            [AnyValue::String(username.to_string())],
            "test",
        ));
        let manager: Arc<dyn WebSecurityManager> = Arc::new(DefaultWebSecurityManager::default());
        Arc::new(WebDelegatingSubject::new(
            Some(principals),
            true,
            None,
            None,
            false,
            manager,
        ))
    }

    #[tokio::test]
    async fn concurrent_web_tasks_keep_their_subject_across_awaits() {
        let alice = with_subject(subject("alice"), async {
            tokio::task::yield_now().await;
            current_subject()
                .expect("Alice is bound to this task")
                .get_principal()
                .await
                .expect("Alice has a principal")
                .to_string()
        });
        let bob = with_subject(subject("bob"), async {
            tokio::task::yield_now().await;
            current_subject()
                .expect("Bob is bound to this task")
                .get_principal()
                .await
                .expect("Bob has a principal")
                .to_string()
        });

        let (alice, bob) = tokio::join!(alice, bob);
        assert_eq!(alice, "alice");
        assert_eq!(bob, "bob");
        assert!(current_subject().is_none());
    }
}
