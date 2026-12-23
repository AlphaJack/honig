//! The keywords of a schema (JSON Schema 2020-12, the OpenAPI dialect and the older drafts that an upgrade reads) and
//! the members of the other OpenAPI objects. Each name is written once, in a call of `names!` below.

/// Declares the enum `$name` with the variant and the name of each member.
macro_rules! names {
    ($(#[$meta:meta])* $name:ident { $($variant:ident = $text:literal,)* }) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
        pub(crate) enum $name {
            $(#[doc = concat!("`", $text, "`.")] $variant,)*
        }

        impl $name {
            /// Returns the name in the document.
            pub(crate) const fn as_str(self) -> &'static str {
                match self {
                    $(Self::$variant => $text,)*
                }
            }

            /// Returns the variant whose name is `name`.
            pub(crate) fn of(name: &str) -> Option<Self> {
                match name {
                    $($text => Some(Self::$variant),)*
                    _ => None,
                }
            }
        }

        impl AsRef<str> for $name {
            fn as_ref(&self) -> &str {
                self.as_str()
            }
        }

        impl MemberName for $name {
            const ALL: &[Self] = &[$(Self::$variant,)*];
        }
    };
}

/// The name of a member of a JSON object in the description: a schema [`Keyword`] or an OpenAPI [`Member`].
pub(crate) trait MemberName: AsRef<str> + Copy + 'static {
    /// Every variant, in declaration order.
    const ALL: &[Self];
}

names! {
    /// A keyword of a schema, by its name in the document.
    Keyword {
        MetaSchema = "$schema",
        Id = "$id",
        Ref = "$ref",
        Anchor = "$anchor",
        DynamicRef = "$dynamicRef",
        DynamicAnchor = "$dynamicAnchor",
        Vocabulary = "$vocabulary",
        Comment = "$comment",
        Defs = "$defs",
        AllOf = "allOf",
        AnyOf = "anyOf",
        OneOf = "oneOf",
        Not = "not",
        If = "if",
        Then = "then",
        Else = "else",
        DependentSchemas = "dependentSchemas",
        PrefixItems = "prefixItems",
        Items = "items",
        Contains = "contains",
        Properties = "properties",
        PatternProperties = "patternProperties",
        AdditionalProperties = "additionalProperties",
        PropertyNames = "propertyNames",
        UnevaluatedItems = "unevaluatedItems",
        UnevaluatedProperties = "unevaluatedProperties",
        Type = "type",
        Enum = "enum",
        Const = "const",
        MultipleOf = "multipleOf",
        Maximum = "maximum",
        ExclusiveMaximum = "exclusiveMaximum",
        Minimum = "minimum",
        ExclusiveMinimum = "exclusiveMinimum",
        MaxLength = "maxLength",
        MinLength = "minLength",
        Pattern = "pattern",
        MaxItems = "maxItems",
        MinItems = "minItems",
        UniqueItems = "uniqueItems",
        MaxContains = "maxContains",
        MinContains = "minContains",
        MaxProperties = "maxProperties",
        MinProperties = "minProperties",
        Required = "required",
        DependentRequired = "dependentRequired",
        Format = "format",
        ContentEncoding = "contentEncoding",
        ContentMediaType = "contentMediaType",
        ContentSchema = "contentSchema",
        Title = "title",
        Description = "description",
        Default = "default",
        Deprecated = "deprecated",
        ReadOnly = "readOnly",
        WriteOnly = "writeOnly",
        Examples = "examples",
        Discriminator = "discriminator",
        Xml = "xml",
        ExternalDocs = "externalDocs",
        Example = "example",
        Definitions = "definitions",
        Dependencies = "dependencies",
        AdditionalItems = "additionalItems",
        RecursiveRef = "$recursiveRef",
        RecursiveAnchor = "$recursiveAnchor",
        Nullable = "nullable",
        Summary = "summary",
    }
}

names! {
    /// A member of an OpenAPI or AsyncAPI object other than a schema, by its name in the document.
    Member {
        OpenApi = "openapi",
        Info = "info",
        Components = "components",
        Schemas = "schemas",
        RequestBodies = "requestBodies",
        SecuritySchemes = "securitySchemes",
        Responses = "responses",
        Paths = "paths",
        Webhooks = "webhooks",
        Servers = "servers",
        Security = "security",
        Tags = "tags",
        OperationId = "operationId",
        OperationRef = "operationRef",
        Parameters = "parameters",
        RequestBody = "requestBody",
        Callbacks = "callbacks",
        AdditionalOperations = "additionalOperations",
        Name = "name",
        In = "in",
        Style = "style",
        Explode = "explode",
        AllowReserved = "allowReserved",
        AllowEmptyValue = "allowEmptyValue",
        Schema = "schema",
        Content = "content",
        ItemSchema = "itemSchema",
        Encoding = "encoding",
        PrefixEncoding = "prefixEncoding",
        ItemEncoding = "itemEncoding",
        ContentType = "contentType",
        Headers = "headers",
        Links = "links",
        Value = "value",
        DataValue = "dataValue",
        SerializedValue = "serializedValue",
        ExternalValue = "externalValue",
        Ref = "$ref",
        Summary = "summary",
        Description = "description",
        Deprecated = "deprecated",
        Required = "required",
        Default = "default",
        Example = "example",
        Examples = "examples",
        ExternalDocs = "externalDocs",
        Url = "url",
        Type = "type",
        Scheme = "scheme",
        Flows = "flows",
        AuthorizationUrl = "authorizationUrl",
        TokenUrl = "tokenUrl",
        Scopes = "scopes",
        PropertyName = "propertyName",
        Mapping = "mapping",
        DefaultMapping = "defaultMapping",
        Host = "host",
        BasePath = "basePath",
        Schemes = "schemes",
        Consumes = "consumes",
        Produces = "produces",
        Definitions = "definitions",
        SecurityDefinitions = "securityDefinitions",
        CollectionFormat = "collectionFormat",
        Flow = "flow",
        Swagger = "swagger",
        Title = "title",
        TermsOfService = "termsOfService",
        Contact = "contact",
        License = "license",
        Version = "version",
        OpenIdConnectUrl = "openIdConnectUrl",
        BearerFormat = "bearerFormat",
        AsyncApi = "asyncapi",
        Channels = "channels",
        Operations = "operations",
        AvailableScopes = "availableScopes",
        Protocol = "protocol",
        Pathname = "pathname",
        Variables = "variables",
        Bindings = "bindings",
        Location = "location",
        Address = "address",
        Action = "action",
        Messages = "messages",
        Reply = "reply",
        Traits = "traits",
        DefaultContentType = "defaultContentType",
        Payload = "payload",
        SchemaFormat = "schemaFormat",
        CorrelationId = "correlationId",
        Identifier = "identifier",
        SelfUri = "$self",
        DeviceAuthorization = "deviceAuthorization",
        DeviceAuthorizationUrl = "deviceAuthorizationUrl",
        JsonSchemaDialect = "jsonSchemaDialect",
        NodeType = "nodeType",
        Attribute = "attribute",
        Wrapped = "wrapped",
        Parent = "parent",
        Namespace = "namespace",
        Prefix = "prefix",
        PathItems = "pathItems",
        MediaTypes = "mediaTypes",
        Query = "query",
        Kind = "kind",
        Oauth2MetadataUrl = "oauth2MetadataUrl",
        Channel = "channel",
        Message = "message",
        MessageId = "messageId",
        BaseTopic = "baseTopic",
        Events = "events",
        Stream = "stream",
        Topics = "topics",
        Method = "method",
        Ws = "ws",
        Http = "http",
        StatusCode = "statusCode",
        SchemeVersion = "schemeVersion",
        ProtocolVersion = "protocolVersion",
        Overlay = "overlay",
        Extends = "extends",
        Actions = "actions",
        Target = "target",
        Update = "update",
        Copy = "copy",
        Remove = "remove",
        Fields = "fields",
    }
}

/// What the generator knows about a keyword: [`Keyword::is`] tells whether a keyword is in a category.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Category {
    /// Describes a schema and asserts nothing about its value.
    Descriptive,
    /// Text for the reader alone: no example and no flag. A member of a union group may carry it beside its `anyOf`.
    Prose,
    /// Never changes the type, beside the descriptive keywords.
    TypeNeutral,
    /// Asserts something about a value whatever its type: a schema without `type` that has one is checked at run time.
    Asserts,
    /// A typed check covers it only in some shapes: in any other, generation stops and says so.
    Untyped,
    /// The type of a schema carries it for a string: a text body with one of them takes that type.
    Text,
    /// Its value is literal data, not a schema.
    Data,
    /// Describes a value and never changes its type: beside a `$ref` it changes nothing.
    Annotation,
    /// A value that the schema accepts need not meet its subschema: it applies to some values only, or turns what it
    /// accepts around.
    Optional,
    /// A value may meet the schema while it fails the subschema: a schema that refers back to itself through it has no
    /// least meaning.
    Negates,
    /// Applies to no value: it scopes, identifies or annotates the schema. A copy of a generic schema keeps the
    /// site's.
    Unapplied,
    /// Its value is a map of names to schemas: a name such as `default` is no keyword there.
    SchemaMap,
    /// Its value is a list of schemas.
    SchemaList,
    /// Its value is one schema.
    SchemaValue,
    /// A Swagger 2.0 parameter, header or items object carries it inline: the upgrade moves it into a schema.
    Inline,
}

/// The keywords of each category in declaration order, indexed by the category: a slice beside its length.
const BY_CATEGORY: [([Keyword; Keyword::ALL.len()], usize); Category::Inline as usize + 1] = {
    let mut table = [([Keyword::Ref; Keyword::ALL.len()], 0); Category::Inline as usize + 1];
    let mut k = 0;
    while k < Keyword::ALL.len() {
        let categories = Keyword::ALL[k].categories();
        let mut c = 0;
        while c < categories.len() {
            let (keywords, len) = &mut table[categories[c] as usize];
            keywords[*len] = Keyword::ALL[k];
            *len += 1;
            c += 1;
        }
        k += 1;
    }
    table
};

impl Keyword {
    /// Is the keyword in category `c`?
    pub(crate) fn is(self, c: Category) -> bool {
        self.categories().contains(&c)
    }

    /// Returns each keyword of category `c`, in declaration order.
    pub(crate) fn all(c: Category) -> impl Iterator<Item = Self> {
        let (keywords, len) = &BY_CATEGORY[c as usize];
        keywords[..*len].iter().copied()
    }

    /// Returns the categories of the keyword. A new keyword does not compile until it has an arm here.
    const fn categories(self) -> &'static [Category] {
        match self {
            Self::MetaSchema | Self::Anchor | Self::DynamicAnchor => &[Category::TypeNeutral, Category::Unapplied],
            Self::Id | Self::ContentEncoding | Self::ContentMediaType | Self::Discriminator | Self::Xml => {
                &[Category::TypeNeutral]
            }
            Self::Ref
            | Self::DynamicRef
            | Self::Vocabulary
            | Self::RecursiveRef
            | Self::RecursiveAnchor
            | Self::Nullable
            | Self::AdditionalItems => &[],
            Self::ReadOnly | Self::WriteOnly => &[Category::TypeNeutral, Category::Annotation],
            Self::Type => &[Category::Inline],
            Self::Comment | Self::Title | Self::Description => {
                &[Category::Descriptive, Category::Prose, Category::Annotation, Category::Unapplied]
            }
            Self::Defs | Self::Definitions => &[Category::TypeNeutral, Category::SchemaMap, Category::Unapplied],
            Self::AllOf | Self::AnyOf => &[Category::SchemaList],
            Self::OneOf => &[Category::SchemaList, Category::Negates],
            Self::Not | Self::If => &[Category::Untyped, Category::SchemaValue, Category::Optional, Category::Negates],
            Self::Then | Self::Else | Self::PropertyNames | Self::UnevaluatedItems | Self::UnevaluatedProperties => {
                &[Category::Untyped, Category::SchemaValue, Category::Optional]
            }
            Self::Contains => &[Category::Untyped, Category::SchemaValue],
            Self::DependentSchemas | Self::PatternProperties => {
                &[Category::Untyped, Category::SchemaMap, Category::Optional]
            }
            Self::PrefixItems => &[Category::Asserts, Category::SchemaList, Category::Optional],
            Self::Items => &[Category::Asserts, Category::SchemaValue, Category::Inline, Category::Optional],
            Self::AdditionalProperties => &[Category::Asserts, Category::SchemaValue, Category::Optional],
            Self::Properties => &[Category::SchemaMap],
            Self::Enum => &[Category::Asserts, Category::Text, Category::Data, Category::Inline],
            Self::Const => &[Category::Asserts, Category::Text, Category::Data],
            Self::MultipleOf
            | Self::Maximum
            | Self::ExclusiveMaximum
            | Self::Minimum
            | Self::ExclusiveMinimum
            | Self::MaxItems
            | Self::MinItems
            | Self::UniqueItems => &[Category::Asserts, Category::Inline],
            Self::MaxProperties | Self::MinProperties | Self::Required => &[Category::Asserts],
            Self::MaxLength | Self::MinLength | Self::Pattern => &[Category::Asserts, Category::Text, Category::Inline],
            Self::MaxContains | Self::MinContains | Self::DependentRequired | Self::Dependencies => {
                &[Category::Untyped]
            }
            Self::Format => &[Category::TypeNeutral, Category::Asserts, Category::Inline],
            Self::Default => &[Category::TypeNeutral, Category::Data, Category::Inline, Category::Annotation],
            Self::ExternalDocs | Self::Summary => &[Category::Descriptive, Category::Annotation],
            Self::Deprecated => &[Category::Descriptive, Category::Annotation, Category::Unapplied],
            Self::Examples | Self::Example => {
                &[Category::Descriptive, Category::Data, Category::Annotation, Category::Unapplied]
            }
            Self::ContentSchema => &[Category::SchemaValue, Category::Optional],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Category, Keyword, MemberName as _};

    #[test]
    fn each_category_lists_its_keywords_in_declaration_order() {
        for c in [
            Category::Descriptive,
            Category::Prose,
            Category::TypeNeutral,
            Category::Asserts,
            Category::Untyped,
            Category::Text,
            Category::Data,
            Category::Annotation,
            Category::Optional,
            Category::Negates,
            Category::Unapplied,
            Category::SchemaMap,
            Category::SchemaList,
            Category::SchemaValue,
            Category::Inline,
        ] {
            let listed: Vec<Keyword> = Keyword::all(c).collect();
            let expected: Vec<Keyword> = Keyword::ALL.iter().copied().filter(|k| k.is(c)).collect();
            assert_eq!(listed, expected, "{c:?}");
        }
    }
}
