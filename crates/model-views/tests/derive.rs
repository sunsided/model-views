use model_views::{Patch, View, ViewModeCreate, ViewModeGet, ViewModePatch, Views};

#[derive(Debug, Views)]
#[cfg_attr(feature = "serde", views(serde = true))]
#[cfg_attr(not(feature = "serde"), views(serde = false))]
pub struct TestModel {
    #[views(get = "required", create = "forbidden", patch = "forbidden")]
    pub id: u64,
    #[views(get = "required")]
    pub name: String,
    #[views(get = "required", create = "optional", patch = "optional")]
    pub author: NestedModel,
}

#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Views)]
#[cfg_attr(feature = "serde", views(serde = true))]
#[cfg_attr(not(feature = "serde"), views(serde = false))]
pub struct NestedModel {
    #[views(get = "required", create = "forbidden", patch = "forbidden")]
    pub id: u64,
    #[views(get = "required")]
    pub name: String,
}

#[test]
fn it_works() {
    let _ = TestModel {
        id: 1,
        name: "foo".to_string(),
        author: NestedModel {
            id: 1,
            name: "foo".to_string(),
        },
    };

    let _create = TestModelCreate {
        name: "foo".to_string(),
        author: None,
    };

    let _patch = TestModelPatch {
        name: Patch::Update("foo".to_string()),
        author: Patch::Update(Some(NestedModelPatch {
            name: Patch::Update("foo".to_string()),
        })),
    };

    let _read = TestModelGet {
        id: 1,
        name: "foo".to_string(),
        author: NestedModelGet {
            id: 1,
            name: "foo".to_string(),
        },
    };
}

#[derive(Views)]
pub struct Container<T: View<ViewModeGet> + View<ViewModeCreate>, const N: usize> {
    #[views(patch = "forbidden")]
    pub value: T,
}

#[derive(Views)]
#[views(crate = "model_views")]
pub struct ReadOnly {
    #[views(create = "forbidden", patch = "forbidden")]
    pub id: usize,
}

#[test]
fn generics_keep_their_bounds() {
    assert_eq!(ContainerGet::<u64, 3> { value: 1 }.value, 1);
}

#[test]
fn all_forbidden_view_is_an_empty_struct() {
    let _: <ReadOnly as View<ViewModeCreate>>::Type = ReadOnlyCreate {};
    let _: <ReadOnly as View<ViewModePatch>>::Type = ReadOnlyPatch {};
}

#[cfg(feature = "serde")]
#[allow(dead_code)] // The models only exist to derive views from.
mod serde_json_format {
    use super::*;
    use serde_json::{from_str, to_string};

    const fn five() -> u8 {
        5
    }

    #[derive(serde::Serialize, Views)]
    #[views(serde)]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    pub struct Account {
        #[serde(rename = "kind")]
        pub type_name: String,
        #[views(create = "optional", patch = "optional")]
        pub e_mail: String,
        pub nick: Option<String>,
        #[serde(default = "five")]
        pub level: u8,
        #[serde(default = "five")]
        #[views(create = "optional")]
        pub rank: u8,
        #[serde(skip)]
        pub password: String,
        #[serde(default)]
        pub children: Vec<NestedModel>,
    }

    #[test]
    fn missing_patch_fields_are_ignored() {
        let p: AccountPatch = from_str("{}").unwrap();
        assert_eq!(p.type_name, Patch::Ignore);
        assert_eq!(p.e_mail, Patch::Ignore);
        assert_eq!(p.nick, Patch::Ignore);
        assert_eq!(p.level, Patch::Ignore);
        assert!(p.children.is_ignore());
    }

    #[test]
    fn null_clears_optional_and_is_rejected_for_required() {
        let p: AccountPatch = from_str(r#"{"eMail":null,"nick":null}"#).unwrap();
        assert_eq!(p.e_mail, Patch::Update(None));
        assert_eq!(p.nick, Patch::Update(None));
        assert!(from_str::<AccountPatch>(r#"{"kind":null}"#).is_err());
    }

    #[test]
    fn present_patch_fields_are_updates() {
        let p: AccountPatch =
            from_str(r#"{"kind":"a","eMail":"b","children":[{"name":"c"}]}"#).unwrap();
        assert_eq!(p.type_name, Patch::Update("a".to_string()));
        assert_eq!(p.e_mail, Patch::Update(Some("b".to_string())));
        assert_eq!(p.children.into_option().unwrap()[0].name, "c");
    }

    #[test]
    fn create_uses_model_defaults_only_for_required_fields() {
        let c: AccountCreate = from_str(r#"{"kind":"a"}"#).unwrap();
        assert_eq!((c.level, c.rank, c.e_mail), (5, None, None));
    }

    #[test]
    fn skipped_fields_cannot_be_read_or_written() {
        let get = AccountGet {
            type_name: "a".to_string(),
            e_mail: "b".to_string(),
            nick: None,
            level: 1,
            rank: 2,
            password: "secret".to_string(),
            children: vec![],
        };
        assert_eq!(
            to_string(&get).unwrap(),
            r#"{"kind":"a","eMail":"b","nick":null,"level":1,"rank":2,"children":[]}"#
        );
        assert!(from_str::<AccountPatch>(r#"{"password":"x"}"#).is_err());
    }

    #[cfg(all(feature = "uuid", feature = "chrono"))]
    #[test]
    fn uuid_and_chrono_fields_work_with_serde() {
        #[derive(Views)]
        #[views(serde)]
        pub struct Event {
            pub id: uuid::Uuid,
            pub at: chrono::DateTime<chrono::Utc>,
        }
        assert!(from_str::<EventPatch>("{}").unwrap().at.is_ignore());
    }

    #[cfg(feature = "jiff")]
    #[test]
    fn jiff_fields_work_with_serde() {
        #[derive(Views)]
        #[views(serde)]
        pub struct Event {
            pub at: jiff::Timestamp,
            pub zoned: jiff::ZonedDateTime,
            pub date: jiff::civil::Date,
            pub date_time: jiff::civil::DateTime,
            pub time: jiff::civil::Time,
        }
        let p: EventPatch =
            from_str(r#"{"at":"1970-01-01T00:00:00Z","date":"2025-01-02"}"#).unwrap();
        assert_eq!(p.at, Patch::Update(jiff::Timestamp::UNIX_EPOCH));
        assert_eq!(p.date, Patch::Update(jiff::civil::date(2025, 1, 2)));
        assert!(p.zoned.is_ignore());
    }

    #[cfg(feature = "time")]
    #[test]
    fn time_fields_work_with_serde() {
        #[derive(Views)]
        #[views(serde)]
        pub struct Event {
            pub at: time::OffsetDateTime,
            pub local: time::PrimitiveDateTime,
            pub date: time::Date,
            pub time: time::Time,
        }
        let epoch = time::OffsetDateTime::UNIX_EPOCH;
        let json = format!(r#"{{"at":{}}}"#, to_string(&epoch).unwrap());
        assert!(json.contains('['), "documented default format: {json}");
        let p: EventPatch = from_str(&json).unwrap();
        assert_eq!(p.at, Patch::Update(epoch));
        assert!(p.date.is_ignore());
    }

    #[derive(Views)]
    #[views(serde)]
    pub struct Page<T: View<ViewModeGet> + View<ViewModeCreate> + View<ViewModePatch>> {
        pub total: u64,
        pub item: T,
        pub items: Vec<T>,
        #[views(create = "optional", patch = "optional")]
        pub extra: T,
        #[views(get = "forbidden", create = "forbidden", patch = "forbidden")]
        pub hidden: T,
    }

    #[derive(Views)]
    #[views(serde)]
    pub struct Outer {
        pub page: Page<NestedModel>,
    }

    #[test]
    fn generic_get_view_serializes() {
        let nested = || NestedModelGet {
            id: 1,
            name: "a".to_string(),
        };
        let page = PageGet::<NestedModel> {
            total: 1,
            item: nested(),
            items: vec![nested()],
            extra: nested(),
        };
        let n = r#"{"id":1,"name":"a"}"#;
        assert_eq!(
            to_string(&OuterGet { page }).unwrap(),
            format!(r#"{{"page":{{"total":1,"item":{n},"items":[{n}],"extra":{n}}}}}"#)
        );
    }

    // NestedModel is not `Default`, so these also check that no such bound sneaks in.
    #[test]
    fn generic_create_and_patch_views_deserialize() {
        let c: PageCreate<NestedModel> =
            from_str(r#"{"total":1,"item":{"name":"b"},"items":[{"name":"c"}]}"#).unwrap();
        assert_eq!((c.item.name.as_str(), c.items[0].name.as_str()), ("b", "c"));
        assert!(c.extra.is_none());

        let p: PagePatch<NestedModel> = from_str(r#"{"extra":null,"item":{"name":"z"}}"#).unwrap();
        assert!(matches!(p.extra, Patch::Update(None)));
        assert!(p.total.is_ignore() && p.items.is_ignore());
        assert_eq!(
            p.item.into_option().unwrap().name,
            Patch::Update("z".to_string())
        );

        let o: OuterPatch = from_str(r#"{"page":{"total":5}}"#).unwrap();
        assert_eq!(o.page.into_option().unwrap().total, Patch::Update(5));
    }

    #[derive(serde::Serialize, Views)]
    #[views(serde)]
    pub struct OwnBound<T: View<ViewModeGet> + View<ViewModeCreate> + View<ViewModePatch>> {
        #[serde(
            default,
            bound(
                serialize = "T: serde::Serialize, <T as View<ViewModeGet>>::Type: serde::Serialize",
                deserialize = "<T as View<ViewModeCreate>>::Type: serde::Deserialize<'de> + Default, \
                               <T as View<ViewModePatch>>::Type: serde::Deserialize<'de>"
            )
        )]
        pub value: T,
    }

    #[test]
    fn own_bounds_allow_a_default_on_generic_fields() {
        assert_eq!(from_str::<OwnBoundCreate<u64>>("{}").unwrap().value, 0);
        assert!(
            from_str::<OwnBoundPatch<u64>>("{}")
                .unwrap()
                .value
                .is_ignore()
        );
    }
}
