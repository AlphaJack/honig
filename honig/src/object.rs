//! The object types of a generated module, written by one macro each: the struct as it is, and its `Serialize` and
//! `Deserialize` through `NoSeq`, either or both.

/// Writes an object type: the struct as it is given, with the serde attributes of each field, and each trait of
/// `#[impls(Serialize, Deserialize)]` first on it, which its derive lists too. `Deserialize` decodes through `NoSeq`:
/// `type: object` accepts no array. The body is a struct, so it looks and prints as one. The macro takes it in one
/// step, so a struct of any number of fields stays inside the recursion limit.
///
/// `#[unique_keys]` next writes through `UniqueKeys`: an extra map may not repeat a declared name.
#[doc(hidden)]
#[macro_export]
macro_rules! object {
    (#[impls($($side:ident),*)] #[unique_keys] $(#[$m:meta])* $vis:vis struct $name:ident { $($body:tt)* }) => {
        $crate::object!(@impl [$($side)*] [$(#[$m])*] [$vis] $name [UniqueKeys] $($body)*);
    };
    (#[impls($($side:ident),*)] $(#[$m:meta])* $vis:vis struct $name:ident { $($body:tt)* }) => {
        $crate::object!(@impl [$($side)*] [$(#[$m])*] [$vis] $name [] $($body)*);
    };
    (@impl [$($side:ident)*] [$(#[$m:meta])*] [$vis:vis] $name:ident $enc:tt $($body:tt)*) => {
        $(#[$m])*
        #[serde(remote = "Self")]
        $vis struct $name { $($body)* }
        $($crate::object!(@$side $name $enc);)*
    };
    (@Deserialize $name:ident $enc:tt) => {
        impl<'de> ::serde::Deserialize<'de> for $name {
            fn deserialize<D: ::serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
                Self::deserialize($crate::__private::NoSeq(d))
            }
        }
    };
    (@Serialize $name:ident [$($enc:ident)?]) => {
        impl ::serde::Serialize for $name {
            fn serialize<S: ::serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
                Self::serialize(self, $crate::object!(@encode s $($enc)?))
            }
        }
    };
    (@encode $s:ident) => { $s };
    (@encode $s:ident UniqueKeys) => { $crate::__private::UniqueKeys($s) };
}

#[cfg(test)]
mod tests {
    #![expect(unreachable_pub, reason = "`object!` writes public items, here in a private module")]

    crate::object! {
        #[impls(Serialize, Deserialize)]
        #[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
        pub struct Item {
            pub name: String,
            /// The count.
            #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "crate::__private::not_null")]
            pub count: Option<u8>,
            #[serde(default, skip_serializing_if = "Option::is_none")]
            pub note: Option<String>,
            #[serde(default, skip_serializing_if = "crate::Nullable::is_absent")]
            pub owner: crate::Nullable<String>,
            #[serde(rename = "type")]
            pub kind: String,
        }
    }

    #[test]
    fn an_object_writes_each_field_as_its_kind() {
        let item: Item = serde_json::from_str(r#"{"name": "a", "note": null, "owner": null, "type": "x"}"#).unwrap();
        assert_eq!((item.count, item.note.as_deref(), item.owner.clone()), (None, None, crate::Nullable::Null));
        assert_eq!(serde_json::to_string(&item).unwrap(), r#"{"name":"a","owner":null,"type":"x"}"#);
        assert!(serde_json::from_str::<Item>(r#"{"name": "a", "count": null, "type": "x"}"#).is_err(), "null count");
        assert!(serde_json::from_str::<Item>(r#"["a", 1, null, null, "x"]"#).is_err(), "an array is no object");
    }

    crate::object! {
        #[impls(Serialize, Deserialize)]
        #[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
        pub struct Shapes {
            pub required: u8,
            #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "crate::__private::not_null")]
            pub optional: Option<u8>,
            #[serde(deserialize_with = "crate::__private::required_nullable")]
            pub nullable: Option<u8>,
            #[serde(default, skip_serializing_if = "crate::Nullable::is_absent")]
            pub optional_nullable: crate::Nullable<u8>,
            #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "crate::__private::not_null")]
            pub tags: Option<Vec<u8>>,
        }
    }

    /// Decodes `{"<field>": <value>}` beside valid values of the other fields, or with `<field>` left out when
    /// `value` is `None`.
    fn decode(field: &str, value: Option<&str>) -> Result<Shapes, serde_json::Error> {
        let mut members = vec![("required", "1"), ("nullable", "1")];
        members.retain(|(name, _)| *name != field);
        members.extend(value.map(|v| (field, v)));
        let text: Vec<String> = members.iter().map(|(name, v)| format!("\"{name}\": {v}")).collect();
        serde_json::from_str(&format!("{{{}}}", text.join(", ")))
    }

    /// The table of "Types": what a missing member, `null` and a value decode as, by the shape of the property.
    #[test]
    fn a_missing_null_or_present_value_decodes_by_the_shape_of_its_property() {
        assert!(decode("required", None).is_err());
        assert!(decode("required", Some("null")).is_err());
        assert_eq!(decode("required", Some("2")).unwrap().required, 2);
        assert_eq!(decode("optional", None).unwrap().optional, None);
        assert!(decode("optional", Some("null")).is_err());
        assert_eq!(decode("optional", Some("2")).unwrap().optional, Some(2));
        assert!(decode("nullable", None).is_err(), "a required member that may be null must still be there");
        assert_eq!(decode("nullable", Some("null")).unwrap().nullable, None);
        assert_eq!(decode("nullable", Some("2")).unwrap().nullable, Some(2));
        assert_eq!(decode("optional_nullable", None).unwrap().optional_nullable, crate::Nullable::Absent);
        assert_eq!(decode("optional_nullable", Some("null")).unwrap().optional_nullable, crate::Nullable::Null);
        assert_eq!(decode("optional_nullable", Some("2")).unwrap().optional_nullable, crate::Nullable::Value(2));
        assert_eq!(decode("tags", None).unwrap().tags, None, "a missing array is no empty one");
        assert_eq!(decode("tags", Some("[]")).unwrap().tags, Some(vec![]));
    }
}
