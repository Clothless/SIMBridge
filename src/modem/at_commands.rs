// AT commands — no line endings here.
// send_command() appends the negotiated ending (\r\n or \r) automatically.

pub const AT_RESET:    &str = "ATZ";
pub const AT_ECHO_OFF: &str = "ATE0";
pub const AT_CHECK:    &str = "AT";

// Signal quality
pub const AT_CSQ:      &str = "AT+CSQ";

// SIM identity
pub const AT_ICCID:     &str = "AT+CCID";
pub const AT_QCCID:     &str = "AT+QCCID";   // Quectel
pub const AT_ICCID_ALT: &str = "AT+ICCID";   // Sierra / some Huawei

// Subscriber identity
pub const AT_IMSI:     &str = "AT+CIMI";

// Phone number stored on SIM
pub const AT_CNUM:     &str = "AT+CNUM";

// Operator
pub const AT_OPERATOR: &str = "AT+COPS?";

// Call control
pub const AT_ANSWER:   &str = "ATA";
pub const AT_HANGUP:   &str = "ATH";
// Dial: format with the number before passing to send_command
// e.g. format!("ATD{};", number)

// SMS
pub const AT_SMS_MODE_TEXT: &str = "AT+CMGF=1";
pub const AT_SMS_LIST:      &str = "AT+CMGL=\"ALL\"";
// Delete: format!("AT+CMGD={}", id)

// Caller ID presentation
pub const AT_CALLER_ID: &str = "AT+CLIP=1";