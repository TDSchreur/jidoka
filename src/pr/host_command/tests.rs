use super::*;

/// What `describe` says for an origin and an optional `jidoka.prProvider`.
fn described(remote: &str, provider: Option<&str>) -> Result<Described, String> {
    describe(&|args| match args {
        ["remote", "get-url", "origin"] => Some(remote.to_owned()),
        ["config", "--get", "jidoka.prProvider"] => provider.map(str::to_owned),
        _ => None,
    })
}

fn github(host: &str, origin: &str) -> Described {
    Described::GitHub {
        host: host.into(),
        owner: "acme".into(),
        repository: "app".into(),
        origin: origin.into(),
    }
}

#[test]
fn github_com_ghe_com_and_enterprise_server_name_their_host() {
    for (remote, host, provider) in [
        ("https://github.com/acme/app.git", "github.com", None),
        ("git@github.com:acme/app.git", "github.com", None),
        ("https://acme.ghe.com/acme/app", "acme.ghe.com", None),
        (
            "ssh://git@Acme.GHE.com:22/acme/app.git",
            "acme.ghe.com",
            None,
        ),
        ("git@acme.ghe.com:acme/app.git", "acme.ghe.com", None),
        (
            "https://git.example.org:8443/acme/app",
            "git.example.org",
            Some("github"),
        ),
    ] {
        assert_eq!(
            described(remote, provider),
            Ok(github(host, remote)),
            "{remote}"
        );
    }
}

#[test]
fn credentials_in_an_https_origin_are_not_shown() {
    let found = described("https://user:token@acme.ghe.com/acme/app", None);
    assert_eq!(
        found,
        Ok(github("acme.ghe.com", "https://acme.ghe.com/acme/app"))
    );
}

#[test]
fn azure_names_organization_project_and_repository() {
    let found = described("https://org@dev.azure.com/org/My%20Project/_git/app", None);
    assert_eq!(
        found,
        Ok(Described::Azure {
            organization: "org".into(),
            project: "My Project".into(),
            repository: "app".into(),
            origin: "https://dev.azure.com/org/My%20Project/_git/app".into(),
        })
    );
}

#[test]
fn codeberg_and_a_chosen_forgejo_server_name_their_host_owner_and_repository() {
    for (remote, host, provider, shown) in [
        (
            "git@codeberg.org:acme/app.git",
            "codeberg.org",
            None,
            "git@codeberg.org:acme/app.git",
        ),
        (
            "https://me:token@git.example.org:3000/acme/app",
            "git.example.org",
            Some("forgejo"),
            "https://git.example.org:3000/acme/app",
        ),
    ] {
        let found = described(remote, provider).unwrap();
        assert_eq!(
            found,
            Described::Forgejo {
                host: host.into(),
                owner: "acme".into(),
                repository: "app".into(),
                origin: shown.into(),
            },
            "{remote}"
        );
        assert_eq!(
            render(&found),
            format!(
                "provider: forgejo\nhost: {host}\nowner: acme\nrepository: app\norigin: {shown}\n"
            )
        );
    }
    let json =
        serde_json::to_value(described("https://codeberg.org/acme/app", None).unwrap()).unwrap();
    assert_eq!(
        json,
        serde_json::json!({"provider":"forgejo","host":"codeberg.org","owner":"acme","repository":"app","origin":"https://codeberg.org/acme/app"})
    );
}

#[test]
fn an_unknown_host_or_missing_origin_says_what_to_fix() {
    let unknown = described("https://git.example.org/acme/app", None).unwrap_err();
    assert!(unknown.contains("jidoka.prProvider github"), "{unknown}");
    assert!(unknown.contains("jidoka.prProvider forgejo"), "{unknown}");
    let none = describe(&|_| None).unwrap_err();
    assert!(none.contains("origin is not configured"), "{none}");
    let path = described("/srv/git/app.git", Some("github")).unwrap_err();
    assert!(path.contains("Cannot read the host"), "{path}");
}

#[test]
fn only_subdomains_of_ghe_com_count_as_github() {
    for remote in [
        "https://ghe.com/acme/app",
        "https://acme.ghe.com.evil.org/acme/app",
        "https://notghe.com/acme/app",
    ] {
        assert!(described(remote, None).is_err(), "{remote}");
    }
}

#[test]
fn json_has_the_provider_and_fields_of_the_host() {
    let json = serde_json::to_value(github("acme.ghe.com", "u")).unwrap();
    assert_eq!(
        json,
        serde_json::json!({"provider":"github","host":"acme.ghe.com","owner":"acme","repository":"app","origin":"u"})
    );
}
