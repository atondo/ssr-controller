#include <Arduino.h>
#include <ArduinoJson.h>

#include <string.h>

namespace {

constexpr uint8_t SSR_PIN = 4;
constexpr uint8_t STATUS_LED_PIN = 8;
constexpr size_t MAX_LINE_LENGTH = 256;
constexpr uint32_t MAX_PULSE_MS = 600000;
constexpr uint32_t MAX_WATCHDOG_MS = 60000;

char inputBuffer[MAX_LINE_LENGTH + 1];
size_t inputLength = 0;
bool discardingInput = false;

bool ssrState = false;
bool pulseActive = false;
uint32_t pulseStartedMs = 0;
uint32_t pulseDurationMs = 0;
uint32_t watchdogMs = 0;
uint32_t lastHostActivityMs = 0;
const char* fault = "";

bool hasElapsed(const uint32_t now, const uint32_t startedAt, const uint32_t duration) {
  return static_cast<uint32_t>(now - startedAt) >= duration;
}

void updateStatusLed() {
  const bool statusOn = ssrState || fault[0] != '\0';
  digitalWrite(STATUS_LED_PIN, statusOn ? LOW : HIGH);
}

void setSsrState(const bool state) {
  ssrState = state;
  digitalWrite(SSR_PIN, state ? HIGH : LOW);
  updateStatusLed();
}

void sendResponse(const bool ok, const char* error = nullptr) {
  JsonDocument response;
  response["ok"] = ok;
  response["ssr"] = ssrState ? 1 : 0;
  response["pulse_active"] = pulseActive;
  response["watchdog_ms"] = watchdogMs;
  response["uptime_ms"] = millis();
  response["fault"] = fault;
  if (error != nullptr) {
    response["error"] = error;
  }

  serializeJson(response, Serial);
  Serial.write('\n');
}

void recordHostActivity(const uint32_t now) {
  lastHostActivityMs = now;
}

int32_t readIntegerField(const JsonDocument& command, const char* field, const int32_t minimum,
                         const int32_t maximum, bool& valid) {
  const JsonVariantConst value = command[field];
  if (!value.is<int32_t>()) {
    valid = false;
    return 0;
  }

  const int32_t integer = value.as<int32_t>();
  if (integer < minimum || integer > maximum) {
    valid = false;
    return 0;
  }

  valid = true;
  return integer;
}

void dispatchCommand(const char* line) {
  JsonDocument command;
  const DeserializationError parseError = deserializeJson(command, line);
  if (parseError) {
    sendResponse(false, "malformed JSON");
    return;
  }

  if (!command.is<JsonObject>()) {
    sendResponse(false, "command must be an object");
    return;
  }

  const JsonVariantConst cmdValue = command["cmd"];
  if (!cmdValue.is<const char*>()) {
    sendResponse(false, "cmd must be a string");
    return;
  }

  const char* cmd = cmdValue.as<const char*>();
  const uint32_t now = millis();
  bool valid = false;

  if (strcmp(cmd, "PING") == 0 || strcmp(cmd, "STATUS") == 0) {
    recordHostActivity(now);
    sendResponse(true);
    return;
  }

  if (strcmp(cmd, "SET") == 0) {
    const int32_t state = readIntegerField(command, "state", 0, 1, valid);
    if (!valid) {
      sendResponse(false, "state must be 0 or 1");
      return;
    }

    if (pulseActive) {
      sendResponse(false, "pulse is active");
      return;
    }

    recordHostActivity(now);
    setSsrState(state == 1);
    sendResponse(true);
    return;
  }

  if (strcmp(cmd, "PULSE") == 0) {
    const int32_t duration = readIntegerField(command, "ms", 1, static_cast<int32_t>(MAX_PULSE_MS), valid);
    if (!valid) {
      sendResponse(false, "ms must be 1..600000");
      return;
    }

    if (pulseActive) {
      sendResponse(false, "pulse already active");
      return;
    }

    recordHostActivity(now);
    pulseActive = true;
    pulseStartedMs = now;
    pulseDurationMs = static_cast<uint32_t>(duration);
    fault = "";
    setSsrState(true);
    sendResponse(true);
    return;
  }

  if (strcmp(cmd, "WATCHDOG") == 0) {
    const int32_t duration = readIntegerField(command, "ms", 0, static_cast<int32_t>(MAX_WATCHDOG_MS), valid);
    if (!valid) {
      sendResponse(false, "ms must be 0..60000");
      return;
    }

    recordHostActivity(now);
    watchdogMs = static_cast<uint32_t>(duration);
    sendResponse(true);
    return;
  }

  sendResponse(false, "unknown command");
}

void processSerial() {
  while (Serial.available() > 0) {
    const int value = Serial.read();
    if (value < 0) {
      return;
    }

    const char incoming = static_cast<char>(value);
    if (incoming == '\n') {
      if (!discardingInput) {
        inputBuffer[inputLength] = '\0';
        dispatchCommand(inputBuffer);
      } else {
        sendResponse(false, "line too long");
        discardingInput = false;
      }
      inputLength = 0;
      return;
    }

    if (incoming == '\r') {
      continue;
    }

    if (discardingInput) {
      continue;
    }

    if (inputLength >= MAX_LINE_LENGTH) {
      discardingInput = true;
      inputLength = 0;
      continue;
    }

    inputBuffer[inputLength++] = incoming;
  }
}

void processTimers() {
  const uint32_t now = millis();

  if (pulseActive && hasElapsed(now, pulseStartedMs, pulseDurationMs)) {
    pulseActive = false;
    pulseDurationMs = 0;
    setSsrState(false);
  }

  if (watchdogMs > 0 && hasElapsed(now, lastHostActivityMs, watchdogMs)) {
    if (ssrState) {
      pulseActive = false;
      pulseDurationMs = 0;
      fault = "watchdog timeout";
      setSsrState(false);
    }
    lastHostActivityMs = now;
  }
}

}  // namespace

void setup() {
  digitalWrite(SSR_PIN, LOW);
  pinMode(SSR_PIN, OUTPUT);

  pinMode(STATUS_LED_PIN, OUTPUT);
  digitalWrite(STATUS_LED_PIN, HIGH);

  Serial.begin(115200);
  Serial.setTxTimeoutMs(0);
  lastHostActivityMs = millis();
}

void loop() {
  processSerial();
  processTimers();
}
