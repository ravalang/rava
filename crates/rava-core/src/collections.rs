//! Closed native collection operations and their role-aware type contracts.
use super::*;
use crate::verification::Check as V;
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum CollectionOp {
    HttpClientCookieJar = 459,
    HttpClientCookieJarBytes = 460,
    HttpClientReadCookieJar = 461,
    HttpClientMergeCookieJars = 462,
    HttpClientSendExchange = 463,
    HttpServerRequestId = 464,
    HttpServerRequestRemaining = 465,
    HttpServerNarrowListenerToAddresses = 466,
    HttpServerNarrowListenerToPeers = 467,
    HttpServerLimitListener = 468,

    HttpServe = 444,
    HttpServerServerAddresses = 445,
    HttpServerAcceptRequest = 446,
    HttpServerRespond = 447,
    HttpServerDiscardReply = 448,
    HttpServerStopServing = 449,
    HttpServerRoutes = 450,
    HttpServerRoute = 451,
    HttpServerTextResponse = 452,
    HttpServerBytesResponse = 453,
    HttpServerEmptyResponse = 454,
    HttpServerHeaderValues = 455,
    HttpServerQueryValues = 456,
    HttpServerTextBody = 457,
    HttpServerRequestStopped = 458,

    Arguments = 133,
    ArgumentBytes = 134,
    ArgumentStrings = 135,
    IntegralNumber = 136,
    CheckTreeLimits = 137,
    JsonTree = 138,
    MakeJson = 139,
    SeededGenerator = 140,
    GenerateBytes = 141,
    EnvironmentValue = 142,
    DeadlineAfter = 143,
    SendItem = 144,
    ReceiveItem = 145,
    FinishSending = 146,
    ClosePorts = 147,
    /// Identifies `run workers` in bundled source; it lowers to `Workers`,
    /// never to a collection operation.
    RunWorkers = 148,
    ReadBytes = 149,
    WriteBytes = 150,
    FlushWriter = 151,
    CloseReader = 152,
    CloseWriter = 153,
    CloseConnection = 154,
    /// The test registration's operations; see `crate::io::TEST_OPERATIONS`.
    MemoryReader = 155,
    MemoryPipe = 156,
    RevokeMemoryAdapters = 157,
    /// Rava.Security's pure values; see `crate::security::OPERATIONS`.
    DigestBytes = 158,
    ReadDigest = 159,
    DigestContent = 160,
    ReadVerificationKey = 161,
    VerificationKeyBytes = 162,
    ReadSignature = 163,
    SignatureBytes = 164,
    VerifySignature = 165,
    ReadAuthenticator = 166,
    AuthenticatorBytes = 167,
    ReadSealedBytes = 168,
    SealedBytes = 169,
    ReadPasswordRecord = 170,
    PasswordRecordBytes = 171,
    IdentifierBytes = 172,
    ReadIdentifier = 173,
    /// Rava.Security's authority operations; see `crate::security::OPERATIONS`.
    SecureBytes = 174,
    NewIdentifier = 175,
    ProtectBytes = 176,
    OpenSecret = 177,
    OpenEncryptionKey = 178,
    OpenAuthenticationKey = 179,
    OpenSigningKey = 180,
    NewEncryptionKey = 181,
    NewAuthenticationKey = 182,
    NewSigningKey = 183,
    VerificationKeyFor = 184,
    AuthenticateBytes = 185,
    VerifyAuthenticator = 186,
    SignBytes = 187,
    SealBytes = 188,
    OpenBytes = 189,
    PasswordRecordFor = 190,
    VerifyPassword = 191,
    ExportSecret = 192,
    ExportEncryptionKey = 193,
    ExportAuthenticationKey = 194,
    ExportSigningKey = 195,
    DestroySecret = 196,
    DestroyEncryptionKey = 197,
    DestroyAuthenticationKey = 198,
    DestroySigningKey = 199,

    Utf8ByteCount = 117,
    ScalarCount = 118,
    GraphemeCount = 119,
    ScalarAt = 120,
    GraphemeAt = 121,
    SliceScalars = 122,
    SliceGraphemes = 123,
    Scalars = 124,
    Graphemes = 125,
    WordSegments = 126,
    Words = 127,
    FindSubstring = 128,
    NormalizeString = 129,
    UppercaseString = 130,
    LowercaseString = 131,
    FoldStringCase = 132,
    /// Rava.String's text operations; see `crate::strings::OPERATIONS`.
    SplitString = 200,
    SplitStringOnce = 201,
    SplitLines = 202,
    TrimWhitespace = 203,
    TrimLeadingWhitespace = 204,
    TrimTrailingWhitespace = 205,
    RemovePrefix = 206,
    RemoveSuffix = 207,
    HasPrefix = 208,
    HasSuffix = 209,
    ReplaceAll = 210,
    ReplaceFirst = 211,
    JoinStrings = 212,
    RepeatString = 213,
    PadStart = 214,
    PadEnd = 215,
    ReverseGraphemes = 216,
    EqualIgnoringCase = 217,
    FindIgnoringCase = 218,
    ParseInteger = 219,
    ParseNatural = 220,
    ParseNumber = 221,
    RenderInteger = 222,
    RenderNatural = 223,
    RenderFraction = 224,
    RenderDecimal = 225,
    /// Rava.Bytes; see `crate::bytes::OPERATIONS`.
    ByteCount = 226,
    ByteAt = 227,
    SliceBytes = 228,
    MakeBytes = 229,
    ByteList = 230,
    ConcatenateBytes = 231,
    FindBytes = 232,
    DecodeUtf8Lossy = 233,
    DecodeUtf8Chunk = 234,
    /// Rava.Text; see `crate::texts::OPERATIONS`.
    ParagraphStrings = 235,
    SummarizeWithOptions = 471,
    JoinText = 469,
    JoinMarkdown = 470,
    /// Compiler-only identities; deliberately refused by `from_code`.
    ListPrepend = 236,
    ListReverse = 237,
    BinaryEncodeHex = 279,
    BinaryDecodeHex = 280,
    BinaryEncodeBase64 = 281,
    BinaryDecodeBase64 = 282,
    BinaryWriteInteger = 283,
    BinaryReadInteger = 284,
    BinaryWriteFloat = 285,
    BinaryReadFloat = 286,
    PatternCompilePattern = 287,
    PatternPatternSource = 288,
    PatternGroupNames = 289,
    PatternHasMatch = 290,
    PatternFirstMatch = 291,
    PatternAllMatches = 292,
    PatternSplitByPattern = 293,
    PatternReplacement = 294,
    PatternReplacementPattern = 295,
    PatternReplacementTemplate = 296,
    PatternReplaceAllMatches = 297,
    PatternReplaceFirstMatch = 298,
    PatternSpliceMatches = 299,
    UrlParseUrl = 300,
    UrlResolveUrl = 301,
    UrlRenderUrl = 302,
    UrlComponents = 303,
    UrlAppendPathSegment = 304,
    UrlAppendQueryParameter = 305,
    UrlReplaceQueryParameters = 306,
    UrlReplaceFragment = 307,
    UrlNormalizedUrl = 308,
    UrlPercentEncode = 309,
    UrlPercentDecode = 310,
    UrlPercentDecodeString = 311,
    UrlEncodeForm = 312,
    UrlDecodeForm = 313,
    UrlQueryParameters = 314,
    HttpHeaderName = 315,
    HttpHeaderNameText = 316,
    HttpHeaderValue = 317,
    HttpHeaderValueText = 318,
    HttpCookie = 319,
    HttpCookieName = 320,
    HttpCookieValue = 321,
    HttpCookieHeader = 322,
    HttpParseCookieHeader = 323,
    CsvParseCsv = 324,
    CsvRenderCsv = 325,
    TomlParseToml = 326,
    TomlRenderToml = 327,
    FilesRootPath = 328,
    FilesChildPath = 329,
    FilesParentPath = 330,
    FilesFileName = 331,
    FilesPathSegments = 332,
    FilesRenderPath = 333,
    FilesNarrowFileRead = 334,
    FilesNarrowFileWrite = 335,
    FilesListDirectory = 336,
    FilesWalkDirectory = 337,
    FilesFileInfo = 338,
    FilesDirectorySnapshot = 339,
    FilesSnapshotChanges = 340,
    FilesOpenFileReader = 341,
    FilesCreateDirectory = 342,
    FilesCreateDirectories = 343,
    FilesRemoveFile = 344,
    FilesRemoveEmptyDirectory = 345,
    FilesRemoveDirectoryTree = 346,
    FilesMovePath = 347,
    FilesOpenFileWriter = 348,
    FilesMakeTemporaryDirectory = 349,
    FilesTemporaryPath = 350,
    FilesFinishTemporaryDirectory = 351,
    ConsoleStandardInput = 352,
    ConsoleStandardOutput = 353,
    ConsoleStandardError = 354,
    ConsoleTerminalInfo = 355,
    ConsoleRenderLine = 356,
    ConsoleExitStatus = 357,
    TimeStartStopwatch = 358,
    TimeElapsedTime = 359,
    TimeWait = 360,
    TimeWaitUntil = 361,
    TimeStartSchedule = 362,
    TimeWaitForNextTick = 363,
    TimeCalendarContext = 364,
    TimeAsCivilTime = 365,
    TimeAsInstant = 366,
    TimeCivilDate = 367,
    TimeMakeCivilDate = 368,
    TimeDatePart = 369,
    TimeCivilParts = 370,
    TimeDateParts = 371,
    TimeWeekday = 372,
    TimeDaysBetween = 373,
    TimeAdvanceDate = 374,
    TimeRenderInstant = 375,
    TimeParseInstant = 376,
    TimeRenderCivilTime = 377,
    TimeRenderCivilDate = 378,
    TimeRenderDuration = 379,
    TimeParseDuration = 380,
    FilesNarrowFileReadToFile = 381,
    FilesNarrowFileWriteToFile = 382,
    FilesRestrictFileRead = 383,
    FilesRestrictFileWrite = 384,
    FilesLimitFileRead = 385,
    FilesLimitFileWrite = 386,
    EnvironmentNarrowEnvironment = 387,
    ConsoleLimitConsole = 388,
    ConsoleReadFromConsole = 389,
    ConsoleWriteToConsole = 390,
    ConsoleFlushConsoleWriter = 391,
    ConsoleCloseConsoleReader = 392,
    ConsoleCloseConsoleWriter = 393,
    FilesReadFromFile = 394,
    FilesWriteToFile = 395,
    FilesFlushFileWriter = 396,
    FilesCloseFileReader = 397,
    FilesCloseFileWriter = 398,
    RenderStrings = 399,
    /// A count written in decimal digits, for the explanation of a failed rule.
    CountText = 400,
    /// How many members of a quantity held and which positions decided it, for the
    /// explanation of a failed rule.
    QuantityText = 401,
    /// The positions of the members that decided a failed quantity.
    HeldPositions = 402,
    HttpClientSendRequest = 403,
    HttpClientOpenResponse = 404,
    HttpClientOpenUpload = 405,
    HttpClientFinishUpload = 406,
    HttpClientRedirectTarget = 407,
    HttpClientReadFromResponse = 408,
    HttpClientCloseResponseReader = 409,
    HttpClientWriteToUpload = 410,
    HttpClientFlushUpload = 411,
    HttpClientAbandonUpload = 412,
    HttpClientNarrowHttpToOrigins = 413,
    HttpClientNarrowHttpToPaths = 414,
    HttpClientRestrictHttp = 415,
    HttpClientLimitHttpUploads = 416,
    HttpClientLimitHttpDownloads = 417,
    DatabaseLeaseDatabase = 418,
    DatabaseExecuteStatement = 419,
    DatabaseQueryRows = 420,
    DatabaseNextRow = 421,
    DatabaseFinishRows = 422,
    DatabaseAbandonRows = 423,
    DatabaseBeginTransaction = 424,
    DatabaseCommitTransaction = 425,
    DatabaseRollbackTransaction = 426,
    DatabaseReleaseDatabase = 427,
    DatabaseCloseDatabase = 428,
    DatabaseColumnValue = 429,
    DatabaseNamedColumn = 430,
    DatabaseColumnInteger = 431,
    DatabaseColumnString = 432,
    DatabaseColumnBytes = 433,
    DatabaseColumnDecimal = 434,
    DatabaseAtDatabaseColumn = 435,
    DatabaseMigrationStatus = 436,
    DatabaseApplyMigrations = 437,
    DatabaseSelectDatabase = 438,
    DatabaseRestrictDatabase = 439,
    DatabaseLimitDatabaseStorage = 440,
    /// A Number in its shown form, for a hole in a string.
    NumberText = 441,
    DecisionsDecide = 442,
    DecisionsDecodeImage = 443,

    StatisticsApproximateTotal = 271,
    StatisticsApproximateAverage = 272,
    StatisticsApproximateVariance = 273,
    StatisticsApproximateStandardDeviation = 274,
    StatisticsApproximateMedian = 275,
    StatisticsApproximateQuantile = 276,
    StatisticsApproximateMinimum = 277,
    StatisticsApproximateMaximum = 278,
    MathematicsDivideIntegers = 238,
    MathematicsGreatestCommonDivisor = 239,
    MathematicsLeastCommonMultiple = 240,
    MathematicsIntegerPower = 241,
    MathematicsIntegerSquareRoot = 242,
    MathematicsNumerator = 243,
    MathematicsDenominator = 244,
    MathematicsNumberPower = 245,
    MathematicsRoundToInteger = 246,
    MathematicsApproximateSubtract = 247,
    MathematicsApproximateMultiply = 248,
    MathematicsApproximateDivide = 249,
    MathematicsApproximateNegate = 250,
    MathematicsApproximateAbsolute = 251,
    MathematicsApproximateCompare = 252,
    MathematicsExactNumber = 253,
    MathematicsApproximateSquareRoot = 254,
    MathematicsApproximateCubeRoot = 255,
    MathematicsApproximateExponential = 256,
    MathematicsApproximateNaturalLogarithm = 257,
    MathematicsApproximateBinaryLogarithm = 258,
    MathematicsApproximateDecimalLogarithm = 259,
    MathematicsApproximatePower = 260,
    MathematicsApproximateSine = 261,
    MathematicsApproximateCosine = 262,
    MathematicsApproximateTangent = 263,
    MathematicsApproximateArcSine = 264,
    MathematicsApproximateArcCosine = 265,
    MathematicsApproximateArcTangent = 266,
    MathematicsApproximateArcTangentOfRatio = 267,
    MathematicsApproximateHypotenuse = 268,
    MathematicsApproximatePi = 269,
    MathematicsApproximateEulerNumber = 270,

    Recipient = 106,
    RecipientAddress = 107,
    MailAttachment = 108,
    MakeEmail = 109,
    EmailSubject = 110,
    EmailText = 111,
    EmailHtml = 112,
    EmailAttachments = 113,
    DeliveryKey = 114,
    SendMessage = 115,
    SendKeyedMessage = 116,

    ConfigureSpeech = 101,
    ConfigureText = 102,
    ConfigureMail = 103,
    TranscribeAudio = 104,
    SummarizeText = 105,
    DecodeAudio = 96,
    AudioInfo = 97,
    AudioBytes = 98,
    Confidence = 99,
    ConfidenceValue = 100,

    SetFromList = 1,
    DictionaryFromPairs = 2,
    CheckedDictionary = 3,
    SetUnion = 4,
    SetIntersection = 5,
    SetDifference = 6,
    Contains = 7,
    Size = 8,
    SetValues = 9,
    OrderedValues = 10,
    OrderedEntries = 11,
    DictionaryLookup = 12,
    SortAscending = 13,
    SortDescending = 14,
    Group = 15,
    Unique = 16,
    Take = 17,
    FiniteDecimal = 18,
    CompileSelector = 19,
    SelectNodes = 20,
    SelectOne = 21,
    ReplaceOne = 22,
    EncodeUtf8 = 33,
    DecodeUtf8 = 34,
    Path = 35,
    RoundNumber = 36,
    RoundWithReceipt = 37,
    Approximate = 38,
    ApproximateAdd = 39,
    ApproximatelyEqual = 40,
    Instant = 41,
    Duration = 42,
    Elapsed = 43,
    AddDuration = 44,
    MakeSeries = 45,
    WindowEvents = 46,
    RecentEvents = 47,
    CivilTime = 48,
    CalendarAdvance = 49,
    CollectPerfect = 50,
    PartitionOutcomes = 51,
    NewCell = 52,
    ReadCell = 53,
    WriteCell = 54,
    Now = 55,
    ReadFile = 56,
    SaveFile = 57,
    ReplaceFile = 58,
    OpenStream = 59,
    NextItem = 60,
    CloseStream = 61,
    OpenFileStream = 62,
    TemporalNanos = 63,
    JsonFromNode = 64,
    JsonRoot = 65,
    ParseJson = 66,
    RenderJson = 67,
    RenderCanonicalJson = 68,
    MakePlainText = 69,
    MakeText = 70,
    PlainText = 71,
    ComposeText = 72,
    SafeUrl = 73,
    SafeApplicationUrl = 74,
    UrlText = 75,
    ParseHtml = 76,
    ParseApplicationHtml = 77,
    RenderHtml = 78,
    ParseMarkdown = 79,
    RenderMarkdown = 80,
    MarkdownToHtml = 81,
    MarkdownToApplicationHtml = 82,
    UiText = 83,
    UiFragment = 84,
    UiFromHtml = 85,
    UiToHtml = 86,
    RenderUi = 87,
    HtmlText = 88,
    HtmlElement = 89,
    HtmlFragment = 90,
    MarkupTextAttribute = 91,
    MarkupUrlAttribute = 92,
    MarkdownFromNode = 93,
    MarkdownRoot = 94,
    UrlLiteral = 95,
}
impl CollectionOp {
    pub fn from_code(code: u32) -> Result<Self, VerificationError> {
        Ok(match code {
            133 => Self::Arguments,
            134 => Self::ArgumentBytes,
            135 => Self::ArgumentStrings,
            136 => Self::IntegralNumber,
            137 => Self::CheckTreeLimits,
            138 => Self::JsonTree,
            139 => Self::MakeJson,
            140 => Self::SeededGenerator,
            141 => Self::GenerateBytes,
            142 => Self::EnvironmentValue,
            143 => Self::DeadlineAfter,
            144 => Self::SendItem,
            145 => Self::ReceiveItem,
            146 => Self::FinishSending,
            147 => Self::ClosePorts,
            148 => Self::RunWorkers,
            459 => Self::HttpClientCookieJar,
            460 => Self::HttpClientCookieJarBytes,
            461 => Self::HttpClientReadCookieJar,
            462 => Self::HttpClientMergeCookieJars,
            463 => Self::HttpClientSendExchange,
            464 => Self::HttpServerRequestId,
            465 => Self::HttpServerRequestRemaining,
            466 => Self::HttpServerNarrowListenerToAddresses,
            467 => Self::HttpServerNarrowListenerToPeers,
            468 => Self::HttpServerLimitListener,

            444 => Self::HttpServe,
            445 => Self::HttpServerServerAddresses,
            446 => Self::HttpServerAcceptRequest,
            447 => Self::HttpServerRespond,
            448 => Self::HttpServerDiscardReply,
            449 => Self::HttpServerStopServing,
            450 => Self::HttpServerRoutes,
            451 => Self::HttpServerRoute,
            452 => Self::HttpServerTextResponse,
            453 => Self::HttpServerBytesResponse,
            454 => Self::HttpServerEmptyResponse,
            455 => Self::HttpServerHeaderValues,
            456 => Self::HttpServerQueryValues,
            457 => Self::HttpServerTextBody,
            458 => Self::HttpServerRequestStopped,

            149 => Self::ReadBytes,
            150 => Self::WriteBytes,
            151 => Self::FlushWriter,
            152 => Self::CloseReader,
            153 => Self::CloseWriter,
            154 => Self::CloseConnection,
            155 => Self::MemoryReader,
            156 => Self::MemoryPipe,
            157 => Self::RevokeMemoryAdapters,
            158 => Self::DigestBytes,
            159 => Self::ReadDigest,
            160 => Self::DigestContent,
            161 => Self::ReadVerificationKey,
            162 => Self::VerificationKeyBytes,
            163 => Self::ReadSignature,
            164 => Self::SignatureBytes,
            165 => Self::VerifySignature,
            166 => Self::ReadAuthenticator,
            167 => Self::AuthenticatorBytes,
            168 => Self::ReadSealedBytes,
            169 => Self::SealedBytes,
            170 => Self::ReadPasswordRecord,
            171 => Self::PasswordRecordBytes,
            172 => Self::IdentifierBytes,
            173 => Self::ReadIdentifier,
            174 => Self::SecureBytes,
            175 => Self::NewIdentifier,
            176 => Self::ProtectBytes,
            177 => Self::OpenSecret,
            178 => Self::OpenEncryptionKey,
            179 => Self::OpenAuthenticationKey,
            180 => Self::OpenSigningKey,
            181 => Self::NewEncryptionKey,
            182 => Self::NewAuthenticationKey,
            183 => Self::NewSigningKey,
            184 => Self::VerificationKeyFor,
            185 => Self::AuthenticateBytes,
            186 => Self::VerifyAuthenticator,
            187 => Self::SignBytes,
            188 => Self::SealBytes,
            189 => Self::OpenBytes,
            190 => Self::PasswordRecordFor,
            191 => Self::VerifyPassword,
            192 => Self::ExportSecret,
            193 => Self::ExportEncryptionKey,
            194 => Self::ExportAuthenticationKey,
            195 => Self::ExportSigningKey,
            196 => Self::DestroySecret,
            197 => Self::DestroyEncryptionKey,
            198 => Self::DestroyAuthenticationKey,
            199 => Self::DestroySigningKey,

            117 => Self::Utf8ByteCount,
            118 => Self::ScalarCount,
            119 => Self::GraphemeCount,
            120 => Self::ScalarAt,
            121 => Self::GraphemeAt,
            122 => Self::SliceScalars,
            123 => Self::SliceGraphemes,
            124 => Self::Scalars,
            125 => Self::Graphemes,
            126 => Self::WordSegments,
            127 => Self::Words,
            128 => Self::FindSubstring,
            129 => Self::NormalizeString,
            130 => Self::UppercaseString,
            131 => Self::LowercaseString,
            132 => Self::FoldStringCase,
            200 => Self::SplitString,
            201 => Self::SplitStringOnce,
            202 => Self::SplitLines,
            203 => Self::TrimWhitespace,
            204 => Self::TrimLeadingWhitespace,
            205 => Self::TrimTrailingWhitespace,
            206 => Self::RemovePrefix,
            207 => Self::RemoveSuffix,
            208 => Self::HasPrefix,
            209 => Self::HasSuffix,
            210 => Self::ReplaceAll,
            211 => Self::ReplaceFirst,
            212 => Self::JoinStrings,
            213 => Self::RepeatString,
            214 => Self::PadStart,
            215 => Self::PadEnd,
            216 => Self::ReverseGraphemes,
            217 => Self::EqualIgnoringCase,
            218 => Self::FindIgnoringCase,
            219 => Self::ParseInteger,
            220 => Self::ParseNatural,
            221 => Self::ParseNumber,
            222 => Self::RenderInteger,
            223 => Self::RenderNatural,
            224 => Self::RenderFraction,
            225 => Self::RenderDecimal,
            226 => Self::ByteCount,
            227 => Self::ByteAt,
            228 => Self::SliceBytes,
            229 => Self::MakeBytes,
            230 => Self::ByteList,
            231 => Self::ConcatenateBytes,
            232 => Self::FindBytes,
            233 => Self::DecodeUtf8Lossy,
            234 => Self::DecodeUtf8Chunk,
            235 => Self::ParagraphStrings,
            471 => Self::SummarizeWithOptions,
            469 => Self::JoinText,
            470 => Self::JoinMarkdown,
            279 => Self::BinaryEncodeHex,
            280 => Self::BinaryDecodeHex,
            281 => Self::BinaryEncodeBase64,
            282 => Self::BinaryDecodeBase64,
            283 => Self::BinaryWriteInteger,
            284 => Self::BinaryReadInteger,
            285 => Self::BinaryWriteFloat,
            286 => Self::BinaryReadFloat,
            287 => Self::PatternCompilePattern,
            288 => Self::PatternPatternSource,
            289 => Self::PatternGroupNames,
            290 => Self::PatternHasMatch,
            291 => Self::PatternFirstMatch,
            292 => Self::PatternAllMatches,
            293 => Self::PatternSplitByPattern,
            294 => Self::PatternReplacement,
            295 => Self::PatternReplacementPattern,
            296 => Self::PatternReplacementTemplate,
            297 => Self::PatternReplaceAllMatches,
            298 => Self::PatternReplaceFirstMatch,
            299 => Self::PatternSpliceMatches,
            300 => Self::UrlParseUrl,
            301 => Self::UrlResolveUrl,
            302 => Self::UrlRenderUrl,
            303 => Self::UrlComponents,
            304 => Self::UrlAppendPathSegment,
            305 => Self::UrlAppendQueryParameter,
            306 => Self::UrlReplaceQueryParameters,
            307 => Self::UrlReplaceFragment,
            308 => Self::UrlNormalizedUrl,
            309 => Self::UrlPercentEncode,
            310 => Self::UrlPercentDecode,
            311 => Self::UrlPercentDecodeString,
            312 => Self::UrlEncodeForm,
            313 => Self::UrlDecodeForm,
            314 => Self::UrlQueryParameters,
            315 => Self::HttpHeaderName,
            316 => Self::HttpHeaderNameText,
            317 => Self::HttpHeaderValue,
            318 => Self::HttpHeaderValueText,
            319 => Self::HttpCookie,
            320 => Self::HttpCookieName,
            321 => Self::HttpCookieValue,
            322 => Self::HttpCookieHeader,
            323 => Self::HttpParseCookieHeader,
            324 => Self::CsvParseCsv,
            325 => Self::CsvRenderCsv,
            326 => Self::TomlParseToml,
            327 => Self::TomlRenderToml,
            328 => Self::FilesRootPath,
            329 => Self::FilesChildPath,
            330 => Self::FilesParentPath,
            331 => Self::FilesFileName,
            332 => Self::FilesPathSegments,
            333 => Self::FilesRenderPath,
            334 => Self::FilesNarrowFileRead,
            335 => Self::FilesNarrowFileWrite,
            336 => Self::FilesListDirectory,
            337 => Self::FilesWalkDirectory,
            338 => Self::FilesFileInfo,
            339 => Self::FilesDirectorySnapshot,
            340 => Self::FilesSnapshotChanges,
            341 => Self::FilesOpenFileReader,
            342 => Self::FilesCreateDirectory,
            343 => Self::FilesCreateDirectories,
            344 => Self::FilesRemoveFile,
            345 => Self::FilesRemoveEmptyDirectory,
            346 => Self::FilesRemoveDirectoryTree,
            347 => Self::FilesMovePath,
            348 => Self::FilesOpenFileWriter,
            349 => Self::FilesMakeTemporaryDirectory,
            350 => Self::FilesTemporaryPath,
            351 => Self::FilesFinishTemporaryDirectory,
            352 => Self::ConsoleStandardInput,
            353 => Self::ConsoleStandardOutput,
            354 => Self::ConsoleStandardError,
            355 => Self::ConsoleTerminalInfo,
            356 => Self::ConsoleRenderLine,
            357 => Self::ConsoleExitStatus,
            358 => Self::TimeStartStopwatch,
            359 => Self::TimeElapsedTime,
            360 => Self::TimeWait,
            361 => Self::TimeWaitUntil,
            362 => Self::TimeStartSchedule,
            363 => Self::TimeWaitForNextTick,
            364 => Self::TimeCalendarContext,
            365 => Self::TimeAsCivilTime,
            366 => Self::TimeAsInstant,
            367 => Self::TimeCivilDate,
            368 => Self::TimeMakeCivilDate,
            369 => Self::TimeDatePart,
            370 => Self::TimeCivilParts,
            371 => Self::TimeDateParts,
            372 => Self::TimeWeekday,
            373 => Self::TimeDaysBetween,
            374 => Self::TimeAdvanceDate,
            375 => Self::TimeRenderInstant,
            376 => Self::TimeParseInstant,
            377 => Self::TimeRenderCivilTime,
            378 => Self::TimeRenderCivilDate,
            379 => Self::TimeRenderDuration,
            380 => Self::TimeParseDuration,
            381 => Self::FilesNarrowFileReadToFile,
            382 => Self::FilesNarrowFileWriteToFile,
            383 => Self::FilesRestrictFileRead,
            384 => Self::FilesRestrictFileWrite,
            385 => Self::FilesLimitFileRead,
            386 => Self::FilesLimitFileWrite,
            387 => Self::EnvironmentNarrowEnvironment,
            388 => Self::ConsoleLimitConsole,
            389 => Self::ConsoleReadFromConsole,
            390 => Self::ConsoleWriteToConsole,
            391 => Self::ConsoleFlushConsoleWriter,
            392 => Self::ConsoleCloseConsoleReader,
            393 => Self::ConsoleCloseConsoleWriter,
            394 => Self::FilesReadFromFile,
            395 => Self::FilesWriteToFile,
            396 => Self::FilesFlushFileWriter,
            397 => Self::FilesCloseFileReader,
            398 => Self::FilesCloseFileWriter,
            399 => Self::RenderStrings,
            400 => Self::CountText,
            401 => Self::QuantityText,
            402 => Self::HeldPositions,
            403 => Self::HttpClientSendRequest,
            404 => Self::HttpClientOpenResponse,
            405 => Self::HttpClientOpenUpload,
            406 => Self::HttpClientFinishUpload,
            407 => Self::HttpClientRedirectTarget,
            408 => Self::HttpClientReadFromResponse,
            409 => Self::HttpClientCloseResponseReader,
            410 => Self::HttpClientWriteToUpload,
            411 => Self::HttpClientFlushUpload,
            412 => Self::HttpClientAbandonUpload,
            413 => Self::HttpClientNarrowHttpToOrigins,
            414 => Self::HttpClientNarrowHttpToPaths,
            415 => Self::HttpClientRestrictHttp,
            416 => Self::HttpClientLimitHttpUploads,
            417 => Self::HttpClientLimitHttpDownloads,
            418 => Self::DatabaseLeaseDatabase,
            419 => Self::DatabaseExecuteStatement,
            420 => Self::DatabaseQueryRows,
            421 => Self::DatabaseNextRow,
            422 => Self::DatabaseFinishRows,
            423 => Self::DatabaseAbandonRows,
            424 => Self::DatabaseBeginTransaction,
            425 => Self::DatabaseCommitTransaction,
            426 => Self::DatabaseRollbackTransaction,
            427 => Self::DatabaseReleaseDatabase,
            428 => Self::DatabaseCloseDatabase,
            429 => Self::DatabaseColumnValue,
            430 => Self::DatabaseNamedColumn,
            431 => Self::DatabaseColumnInteger,
            432 => Self::DatabaseColumnString,
            433 => Self::DatabaseColumnBytes,
            434 => Self::DatabaseColumnDecimal,
            435 => Self::DatabaseAtDatabaseColumn,
            436 => Self::DatabaseMigrationStatus,
            437 => Self::DatabaseApplyMigrations,
            438 => Self::DatabaseSelectDatabase,
            439 => Self::DatabaseRestrictDatabase,
            440 => Self::DatabaseLimitDatabaseStorage,
            441 => Self::NumberText,
            442 => Self::DecisionsDecide,
            443 => Self::DecisionsDecodeImage,

            271 => Self::StatisticsApproximateTotal,
            272 => Self::StatisticsApproximateAverage,
            273 => Self::StatisticsApproximateVariance,
            274 => Self::StatisticsApproximateStandardDeviation,
            275 => Self::StatisticsApproximateMedian,
            276 => Self::StatisticsApproximateQuantile,
            277 => Self::StatisticsApproximateMinimum,
            278 => Self::StatisticsApproximateMaximum,
            238 => Self::MathematicsDivideIntegers,
            239 => Self::MathematicsGreatestCommonDivisor,
            240 => Self::MathematicsLeastCommonMultiple,
            241 => Self::MathematicsIntegerPower,
            242 => Self::MathematicsIntegerSquareRoot,
            243 => Self::MathematicsNumerator,
            244 => Self::MathematicsDenominator,
            245 => Self::MathematicsNumberPower,
            246 => Self::MathematicsRoundToInteger,
            247 => Self::MathematicsApproximateSubtract,
            248 => Self::MathematicsApproximateMultiply,
            249 => Self::MathematicsApproximateDivide,
            250 => Self::MathematicsApproximateNegate,
            251 => Self::MathematicsApproximateAbsolute,
            252 => Self::MathematicsApproximateCompare,
            253 => Self::MathematicsExactNumber,
            254 => Self::MathematicsApproximateSquareRoot,
            255 => Self::MathematicsApproximateCubeRoot,
            256 => Self::MathematicsApproximateExponential,
            257 => Self::MathematicsApproximateNaturalLogarithm,
            258 => Self::MathematicsApproximateBinaryLogarithm,
            259 => Self::MathematicsApproximateDecimalLogarithm,
            260 => Self::MathematicsApproximatePower,
            261 => Self::MathematicsApproximateSine,
            262 => Self::MathematicsApproximateCosine,
            263 => Self::MathematicsApproximateTangent,
            264 => Self::MathematicsApproximateArcSine,
            265 => Self::MathematicsApproximateArcCosine,
            266 => Self::MathematicsApproximateArcTangent,
            267 => Self::MathematicsApproximateArcTangentOfRatio,
            268 => Self::MathematicsApproximateHypotenuse,
            269 => Self::MathematicsApproximatePi,
            270 => Self::MathematicsApproximateEulerNumber,

            106 => Self::Recipient,
            107 => Self::RecipientAddress,
            108 => Self::MailAttachment,
            109 => Self::MakeEmail,
            110 => Self::EmailSubject,
            111 => Self::EmailText,
            112 => Self::EmailHtml,
            113 => Self::EmailAttachments,
            114 => Self::DeliveryKey,
            115 => Self::SendMessage,
            116 => Self::SendKeyedMessage,

            101 => Self::ConfigureSpeech,
            102 => Self::ConfigureText,
            103 => Self::ConfigureMail,
            104 => Self::TranscribeAudio,
            105 => Self::SummarizeText,
            96 => Self::DecodeAudio,
            97 => Self::AudioInfo,
            98 => Self::AudioBytes,
            99 => Self::Confidence,
            100 => Self::ConfidenceValue,

            1 => Self::SetFromList,
            2 => Self::DictionaryFromPairs,
            3 => Self::CheckedDictionary,
            4 => Self::SetUnion,
            5 => Self::SetIntersection,
            6 => Self::SetDifference,
            7 => Self::Contains,
            8 => Self::Size,
            9 => Self::SetValues,
            10 => Self::OrderedValues,
            11 => Self::OrderedEntries,
            12 => Self::DictionaryLookup,
            13 => Self::SortAscending,
            14 => Self::SortDescending,
            15 => Self::Group,
            16 => Self::Unique,
            17 => Self::Take,
            18 => Self::FiniteDecimal,
            19 => Self::CompileSelector,
            20 => Self::SelectNodes,
            21 => Self::SelectOne,
            22 => Self::ReplaceOne,
            33 => Self::EncodeUtf8,
            34 => Self::DecodeUtf8,
            35 => Self::Path,
            36 => Self::RoundNumber,
            37 => Self::RoundWithReceipt,
            38 => Self::Approximate,
            39 => Self::ApproximateAdd,
            40 => Self::ApproximatelyEqual,
            41 => Self::Instant,
            42 => Self::Duration,
            43 => Self::Elapsed,
            44 => Self::AddDuration,
            45 => Self::MakeSeries,
            46 => Self::WindowEvents,
            47 => Self::RecentEvents,
            48 => Self::CivilTime,
            49 => Self::CalendarAdvance,
            50 => Self::CollectPerfect,
            51 => Self::PartitionOutcomes,
            52 => Self::NewCell,
            53 => Self::ReadCell,
            54 => Self::WriteCell,
            55 => Self::Now,
            56 => Self::ReadFile,
            57 => Self::SaveFile,
            58 => Self::ReplaceFile,
            59 => Self::OpenStream,
            60 => Self::NextItem,
            61 => Self::CloseStream,
            62 => Self::OpenFileStream,
            63 => Self::TemporalNanos,
            64 => Self::JsonFromNode,
            65 => Self::JsonRoot,
            66 => Self::ParseJson,
            67 => Self::RenderJson,
            68 => Self::RenderCanonicalJson,
            69 => Self::MakePlainText,
            70 => Self::MakeText,
            71 => Self::PlainText,
            72 => Self::ComposeText,
            73 => Self::SafeUrl,
            74 => Self::SafeApplicationUrl,
            75 => Self::UrlText,
            76 => Self::ParseHtml,
            77 => Self::ParseApplicationHtml,
            78 => Self::RenderHtml,
            79 => Self::ParseMarkdown,
            80 => Self::RenderMarkdown,
            81 => Self::MarkdownToHtml,
            82 => Self::MarkdownToApplicationHtml,
            83 => Self::UiText,
            84 => Self::UiFragment,
            85 => Self::UiFromHtml,
            86 => Self::UiToHtml,
            87 => Self::RenderUi,
            88 => Self::HtmlText,
            89 => Self::HtmlElement,
            90 => Self::HtmlFragment,
            91 => Self::MarkupTextAttribute,
            92 => Self::MarkupUrlAttribute,
            93 => Self::MarkdownFromNode,
            94 => Self::MarkdownRoot,
            95 => Self::UrlLiteral,

            _ => return Err(err(V::UnknownCollectionOperation)),
        })
    }
    pub fn arity(self) -> usize {
        if let Some(op) = crate::strings::OPERATIONS
            .iter()
            .chain(crate::arguments::OPERATIONS)
            .chain(crate::codec::OPERATIONS)
            .chain(crate::random::OPERATIONS)
            .chain(crate::environment::OPERATIONS)
            .chain(crate::io::OPERATIONS)
            .chain(crate::io::TEST_OPERATIONS)
            .chain(crate::work::OPERATIONS)
            .chain(crate::security::OPERATIONS)
            .chain(crate::bytes::OPERATIONS)
            .chain(crate::binary::OPERATIONS)
            .chain(crate::patterns::OPERATIONS)
            .chain(crate::protocols::OPERATIONS)
            .chain(crate::csv::OPERATIONS)
            .chain(crate::toml::OPERATIONS)
            .chain(crate::files::OPERATIONS)
            .chain(crate::console::OPERATIONS)
            .chain(crate::httpclient::OPERATIONS)
            .chain(crate::httpserver::OPERATIONS)
            .chain(crate::database::OPERATIONS)
            .chain(crate::decisions::OPERATIONS)
            .chain(crate::time::OPERATIONS)
            .chain(crate::summaries::OPERATIONS)
            .chain(crate::texts::OPERATIONS)
            .chain(crate::lists::OPERATIONS)
            .chain(crate::statistics::OPERATIONS)
            .chain(crate::mathematics::OPERATIONS)
            .find(|o| o.code == self as u32)
        {
            return op.parameters.len();
        }
        if let Some(op) = resources::OPERATIONS.iter().find(|o| o.code == self as u32) {
            return op.parameters.len();
        }
        match self {
            Self::SetUnion
            | Self::SetIntersection
            | Self::SetDifference
            | Self::Contains
            | Self::DictionaryLookup
            | Self::Take
            | Self::SelectNodes
            | Self::SelectOne => 2,
            Self::ReplaceOne => 3,
            _ => 1,
        }
    }
}

struct Shapes<'a> {
    program: &'a VerifiedProgram,
    roles: BTreeMap<u32, TypeRole>,
}
impl Shapes<'_> {
    fn role(&self, ty: Type) -> TypeRole {
        self.roles
            .get(&ty.native_kind())
            .copied()
            .unwrap_or(TypeRole::Nominal)
    }
    fn fields(&self, ty: Type) -> Result<&[RecordField], VerificationError> {
        match ty {
            Type::Record(id) => Ok(&self.program.records()[id.0].fields),
            _ => Err(err(V::CollectionOperationExpectedARecordCarrier)),
        }
    }
    fn payload(&self, ty: Type, case: usize) -> Result<Type, VerificationError> {
        let Type::Variant(id) = ty else {
            return Err(err(V::CollectionOperationExpectedATaggedResult));
        };
        self.program.variants()[id.0]
            .cases
            .get(case)
            .and_then(|c| c.payload)
            .ok_or_else(|| err(V::CollectionResultPayloadIsMissing))
    }
    fn expect_role(&self, ty: Type, role: TypeRole) -> Result<(), VerificationError> {
        if self.role(ty) == role {
            Ok(())
        } else {
            Err(err(V::CollectionRole)
                .detail(format!("collection operation requires {role:?}"))
                .types(format!("{role:?}"), format!("{:?}", self.role(ty))))
        }
    }
    fn list(&self, ty: Type) -> Result<Type, VerificationError> {
        self.expect_role(ty, TypeRole::List)?;
        let link = self.payload(ty, 1)?;
        Ok(self.fields(link)?[0].ty)
    }
    fn pair(&self, ty: Type) -> Result<(Type, Type), VerificationError> {
        self.expect_role(ty, TypeRole::Pair)?;
        let fields = self.fields(ty)?;
        Ok((fields[0].ty, fields[1].ty))
    }
    fn set(&self, ty: Type) -> Result<Type, VerificationError> {
        self.expect_role(ty, TypeRole::Set)?;
        self.list(self.fields(ty)?[0].ty)
    }
    fn dictionary(&self, ty: Type) -> Result<(Type, Type), VerificationError> {
        self.expect_role(ty, TypeRole::Dictionary)?;
        self.pair(self.list(self.fields(ty)?[0].ty)?)
    }
    fn ordered(&self, ty: Type) -> bool {
        matches!(
            self.role(ty),
            TypeRole::Nat | TypeRole::Index | TypeRole::Position
        ) || self
            .program
            .metadata()
            .iter()
            .any(|m| m.ty == ty && ["Instant", "Duration"].contains(&m.display_name.as_str()))
            || supports_order(ty, self.program.variants())
    }
    fn equatable(&self, ty: Type) -> bool {
        let mut queue = vec![ty];
        let mut seen = std::collections::BTreeSet::new();
        while let Some(ty) = queue.pop() {
            if !seen.insert(ty.native_kind()) {
                continue;
            }
            if self.role(ty) == TypeRole::Function {
                return false;
            }
            match ty {
                Type::Record(id) => {
                    queue.extend(self.program.records()[id.0].fields.iter().map(|f| f.ty))
                }
                Type::Variant(id) => queue.extend(
                    self.program.variants()[id.0]
                        .cases
                        .iter()
                        .filter_map(|c| c.payload),
                ),
                _ => {}
            }
        }
        true
    }
    fn equal(&self, a: Type, b: Type) -> Result<(), VerificationError> {
        if a == b {
            Ok(())
        } else {
            Err(err(V::CollectionElementOrResultTypeMismatch))
        }
    }
    fn signature(
        &self,
        op: CollectionOp,
        args: &[Type],
        out: Type,
    ) -> Result<(), VerificationError> {
        use CollectionOp::*;
        if args.len() != op.arity() {
            return Err(err(V::CollectionArgumentCountMismatch));
        }
        resources::validate_affine_operation(
            self.program,
            op as u32,
            &args.iter().map(|t| t.native_kind()).collect::<Vec<_>>(),
        )?;
        // Operations without arguments, such as the I/O test registration's
        // `revoke memory adapters`, never read `a`; the arity check above
        // guarantees every other operation has one.
        let a = args.first().copied().unwrap_or(Type::Unit);
        match op {
            op if (133..=135).contains(&(op as u32)) => crate::arguments::validate_operation(
                self.program,
                op as u32,
                &args.iter().map(|t| t.native_kind()).collect::<Vec<_>>(),
                out.native_kind(),
            )?,
            op if (136..=139).contains(&(op as u32)) => crate::codec::validate_operation(
                self.program,
                op as u32,
                &args.iter().map(|t| t.native_kind()).collect::<Vec<_>>(),
                out.native_kind(),
            )?,
            op if (140..=141).contains(&(op as u32)) => crate::random::validate_operation(
                self.program,
                op as u32,
                &args.iter().map(|t| t.native_kind()).collect::<Vec<_>>(),
                out.native_kind(),
            )?,
            op if matches!(op as u32, 142 | 387) => crate::environment::validate_operation(
                self.program,
                op as u32,
                &args.iter().map(|t| t.native_kind()).collect::<Vec<_>>(),
                out.native_kind(),
            )?,
            op if op as u32 == 143 || (149..=157).contains(&(op as u32)) => {
                crate::io::validate_operation(
                    self.program,
                    op as u32,
                    &args.iter().map(|t| t.native_kind()).collect::<Vec<_>>(),
                    out.native_kind(),
                )?
            }
            op if (158..=199).contains(&(op as u32)) => crate::security::validate_operation(
                self.program,
                op as u32,
                &args.iter().map(|t| t.native_kind()).collect::<Vec<_>>(),
                out.native_kind(),
            )?,
            op if (144..=147).contains(&(op as u32)) => crate::work::validate_operation(
                self.program,
                op as u32,
                &args.iter().map(|t| t.native_kind()).collect::<Vec<_>>(),
                out.native_kind(),
            )?,
            SummarizeWithOptions => crate::summaries::validate_operation(
                self.program,
                op as u32,
                &args.iter().map(|t| t.native_kind()).collect::<Vec<_>>(),
                out.native_kind(),
            )?,
            op if crate::texts::is_operation(op as u32) => crate::texts::validate_operation(
                self.program,
                op as u32,
                &args.iter().map(|t| t.native_kind()).collect::<Vec<_>>(),
                out.native_kind(),
            )?,
            op if crate::mathematics::is_operation(op as u32) => {
                crate::mathematics::validate_operation(
                    self.program,
                    op as u32,
                    &args.iter().map(|t| t.native_kind()).collect::<Vec<_>>(),
                    out.native_kind(),
                )?
            }
            op if crate::statistics::is_operation(op as u32) => {
                crate::statistics::validate_operation(
                    self.program,
                    op as u32,
                    &args.iter().map(|t| t.native_kind()).collect::<Vec<_>>(),
                    out.native_kind(),
                )?
            }
            op if crate::patterns::is_operation(op as u32) => crate::patterns::validate_operation(
                self.program,
                op as u32,
                &args.iter().map(|t| t.native_kind()).collect::<Vec<_>>(),
                out.native_kind(),
            )?,
            op if crate::time::is_operation(op as u32) => crate::time::validate_operation(
                self.program,
                op as u32,
                &args.iter().map(|t| t.native_kind()).collect::<Vec<_>>(),
                out.native_kind(),
            )?,
            op if crate::console::is_operation(op as u32) => crate::console::validate_operation(
                self.program,
                op as u32,
                &args.iter().map(|t| t.native_kind()).collect::<Vec<_>>(),
                out.native_kind(),
            )?,
            op if crate::files::is_operation(op as u32) => crate::files::validate_operation(
                self.program,
                op as u32,
                &args.iter().map(|t| t.native_kind()).collect::<Vec<_>>(),
                out.native_kind(),
            )?,
            op if crate::database::is_operation(op as u32) => crate::database::validate_operation(
                self.program,
                op as u32,
                &args.iter().map(|t| t.native_kind()).collect::<Vec<_>>(),
                out.native_kind(),
            )?,
            op if crate::decisions::is_operation(op as u32) => {
                crate::decisions::validate_operation(
                    self.program,
                    op as u32,
                    &args.iter().map(|t| t.native_kind()).collect::<Vec<_>>(),
                    out.native_kind(),
                )?
            }
            op if crate::httpserver::is_operation(op as u32) => {
                crate::httpserver::validate_operation(
                    self.program,
                    op as u32,
                    &args.iter().map(|t| t.native_kind()).collect::<Vec<_>>(),
                    out.native_kind(),
                )?
            }
            op if crate::httpclient::is_operation(op as u32) => {
                crate::httpclient::validate_operation(
                    self.program,
                    op as u32,
                    &args.iter().map(|t| t.native_kind()).collect::<Vec<_>>(),
                    out.native_kind(),
                )?
            }
            op if crate::toml::is_operation(op as u32) => crate::toml::validate_operation(
                self.program,
                op as u32,
                &args.iter().map(|t| t.native_kind()).collect::<Vec<_>>(),
                out.native_kind(),
            )?,
            op if crate::csv::is_operation(op as u32) => crate::csv::validate_operation(
                self.program,
                op as u32,
                &args.iter().map(|t| t.native_kind()).collect::<Vec<_>>(),
                out.native_kind(),
            )?,
            op if crate::protocols::is_operation(op as u32) => {
                crate::protocols::validate_operation(
                    self.program,
                    op as u32,
                    &args.iter().map(|t| t.native_kind()).collect::<Vec<_>>(),
                    out.native_kind(),
                )?
            }
            op if crate::binary::is_operation(op as u32) => crate::binary::validate_operation(
                self.program,
                op as u32,
                &args.iter().map(|t| t.native_kind()).collect::<Vec<_>>(),
                out.native_kind(),
            )?,
            op if crate::bytes::is_operation(op as u32) => crate::bytes::validate_operation(
                self.program,
                op as u32,
                &args.iter().map(|t| t.native_kind()).collect::<Vec<_>>(),
                out.native_kind(),
            )?,
            op if crate::strings::is_operation(op as u32) => crate::strings::validate_operation(
                self.program,
                op as u32,
                &args.iter().map(|t| t.native_kind()).collect::<Vec<_>>(),
                out.native_kind(),
            )?,
            op if op == TemporalNanos
                || resources::OPERATIONS
                    .iter()
                    .any(|entry| entry.code == op as u32) =>
            {
                resources::verify_signature(self.program, op as u32, args, out)?
            }
            JsonFromNode | JsonRoot | ParseJson | RenderJson | RenderCanonicalJson
            | FiniteDecimal | CompileSelector | SelectNodes | SelectOne | ReplaceOne => {
                data::verify_operation(self.program, op, args, out)?
            }
            SetFromList => self.equal(self.list(a)?, self.set(out)?)?,
            DictionaryFromPairs => {
                let input = self.pair(self.list(a)?)?;
                let result = self.dictionary(out)?;
                self.equal(input.0, result.0)?;
                self.equal(input.1, result.1)?;
            }
            CheckedDictionary => {
                self.expect_role(out, TypeRole::Outcome)?;
                let (key, value) = self.pair(self.list(a)?)?;
                let dictionary = self.dictionary(self.payload(out, 0)?)?;
                self.equal(key, dictionary.0)?;
                self.equal(value, dictionary.1)?;
                let issue = self.payload(out, 1)?;
                self.expect_role(issue, TypeRole::DuplicateKey)?;
                self.equal(key, self.fields(issue)?[0].ty)?;
            }
            SetUnion | SetIntersection | SetDifference => {
                self.set(a)?;
                self.equal(a, args[1])?;
                self.equal(a, out)?;
            }
            Contains => {
                self.equal(a, self.set(args[1])?)?;
                self.equal(out, Type::Bool)?;
            }
            Size => {
                match self.role(a) {
                    TypeRole::List => {
                        self.list(a)?;
                    }
                    TypeRole::Set => {
                        self.set(a)?;
                    }
                    TypeRole::Dictionary => {
                        self.dictionary(a)?;
                    }
                    _ => return Err(err(V::SizeRequiresListSetOrDictionary)),
                }
                self.expect_role(out, TypeRole::Nat)?;
            }
            SetValues | OrderedValues => {
                let element = self.set(a)?;
                self.equal(element, self.list(out)?)?;
                if op == OrderedValues && !self.ordered(element) {
                    return Err(err(V::OrderedValuesRequireOrderedElements));
                }
            }
            OrderedEntries => {
                let (key, value) = self.dictionary(a)?;
                let (ok, ov) = self.pair(self.list(out)?)?;
                self.equal(key, ok)?;
                self.equal(value, ov)?;
                if !self.ordered(key) {
                    return Err(err(V::OrderedEntriesRequireOrderedKeys));
                }
            }
            DictionaryLookup => {
                let (key, value) = self.dictionary(args[1])?;
                self.equal(a, key)?;
                self.expect_role(out, TypeRole::Option)?;
                self.equal(self.payload(out, 0)?, value)?;
            }
            SortAscending | SortDescending | Unique | Group => {
                let (key, value) = self.pair(self.list(a)?)?;
                if !self.equatable(key) {
                    return Err(err(V::CollectionKeysMustSupportEquality));
                }
                if matches!(op, SortAscending | SortDescending) && !self.ordered(key) {
                    return Err(err(V::SortRequiresOrderedKeys));
                }
                let result = self.list(out)?;
                if op == Group {
                    self.expect_role(result, TypeRole::Group)?;
                    let fields = self.fields(result)?;
                    self.equal(key, fields[0].ty)?;
                    self.equal(value, self.list(fields[1].ty)?)?;
                } else {
                    self.equal(result, value)?;
                }
            }
            Take => {
                self.list(a)?;
                self.expect_role(args[1], TypeRole::Nat)?;
                self.equal(a, out)?;
            }
            _ => return Err(err(V::InvalidOperationIdentity)),
        }
        Ok(())
    }
}

pub(super) fn verify_operations(program: &VerifiedProgram) -> Result<(), VerificationError> {
    let shapes = Shapes {
        program,
        roles: program
            .metadata()
            .iter()
            .map(|m| (m.ty.native_kind(), m.role))
            .collect(),
    };
    for function in program.functions() {
        for block in &function.blocks {
            for i in &block.instructions {
                if let Operation::HttpServe {
                    function: callee,
                    arguments,
                } = &i.operation
                {
                    let dispatcher = program
                        .functions()
                        .get(callee.0)
                        .ok_or_else(|| err(V::UnknownTaskDispatcher).at(i.span))?;
                    if dispatcher.parameters.len() != 3 {
                        return Err(err(V::InvalidTaskOperationDimensions).at(i.span));
                    }
                    crate::httpserver::validate_serve(
                        program,
                        &arguments
                            .iter()
                            .map(|r| function.registers[r.0].ty.native_kind())
                            .collect::<Vec<_>>(),
                        function.registers[i.destination.0].ty.native_kind(),
                        dispatcher.parameters[0].ty.native_kind(),
                        dispatcher.parameters[1].ty.native_kind(),
                        dispatcher.parameters[2].ty.native_kind(),
                        dispatcher.result_type.native_kind(),
                    )
                    .map_err(|e| e.at(i.span))?;
                }
                if let Operation::Workers {
                    function: callee,
                    arguments,
                } = &i.operation
                {
                    let dispatcher = program
                        .functions()
                        .get(callee.0)
                        .ok_or_else(|| err(V::UnknownTaskDispatcher).at(i.span))?;
                    if dispatcher.parameters.len() != 2 {
                        return Err(err(V::TaskDispatcherAcceptsOneClosure).at(i.span));
                    }
                    crate::work::validate_workers(
                        program,
                        &arguments
                            .iter()
                            .map(|r| function.registers[r.0].ty.native_kind())
                            .collect::<Vec<_>>(),
                        function.registers[i.destination.0].ty.native_kind(),
                        dispatcher.parameters[0].ty.native_kind(),
                        dispatcher.parameters[1].ty.native_kind(),
                        dispatcher.result_type.native_kind(),
                    )
                    .map_err(|e| e.at(i.span).subject("run workers"))?;
                }
                if let Operation::Tasks {
                    function: callee,
                    arguments,
                    until_imperfect,
                } = &i.operation
                {
                    let dispatcher = program
                        .functions()
                        .get(callee.0)
                        .ok_or_else(|| err(V::UnknownTaskDispatcher).at(i.span))?;
                    if dispatcher.parameters.len() != 1 {
                        return Err(err(V::TaskDispatcherAcceptsOneClosure).at(i.span));
                    }
                    resources::validate_task_signature(
                        program,
                        &arguments
                            .iter()
                            .map(|r| function.registers[r.0].ty.native_kind())
                            .collect::<Vec<_>>(),
                        function.registers[i.destination.0].ty.native_kind(),
                        dispatcher.parameters[0].ty.native_kind(),
                        dispatcher.result_type.native_kind(),
                        *until_imperfect,
                    )
                    .map_err(|e| e.at(i.span).subject("run tasks"))?;
                }
                if let Operation::Collection {
                    operation,
                    arguments,
                } = &i.operation
                {
                    if let Some(op) = resources::OPERATIONS
                        .iter()
                        .chain(crate::files::OPERATIONS.iter())
                        .chain(crate::console::OPERATIONS.iter())
                        .chain(crate::httpclient::OPERATIONS.iter())
                        .chain(crate::httpserver::OPERATIONS.iter())
                        .chain(crate::database::OPERATIONS.iter())
                        .chain(crate::summaries::OPERATIONS.iter())
                        .chain(crate::time::OPERATIONS.iter())
                        .find(|o| o.code == *operation as u32)
                        && op.effects & !function.effects != 0
                    {
                        return Err(err(V::ResourceOperationExceedsFunctionEffects).at(i.span));
                    }
                    let args = arguments
                        .iter()
                        .map(|r| function.registers[r.0].ty)
                        .collect::<Vec<_>>();
                    shapes
                        .signature(*operation, &args, function.registers[i.destination.0].ty)
                        .map_err(|e| e.at(i.span).subject(operation.diagnostic_name()))?;
                }
            }
        }
    }
    Ok(())
}
