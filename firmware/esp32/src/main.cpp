#include <Arduino.h>
#include <ArduinoJson.h>
#include <Preferences.h>
#include <WiFi.h>
#include <esp_idf_version.h>
#include <esp_now.h>
#include <esp_random.h>
#include <esp_task_wdt.h>
#include <esp_wifi.h>
#include <psa/crypto.h>

#include <string.h>

namespace {

constexpr uint8_t SSR_PIN = 4;
constexpr uint8_t STATUS_LED_PIN = 8;
constexpr size_t MAX_LINE_LENGTH = 1024;
constexpr size_t MAX_MESH_SIZE = 250;
constexpr uint8_t MAX_TTL = 5;
constexpr uint8_t TAG_LENGTH = 8;
constexpr size_t KEY_LENGTH = 32;
constexpr size_t LRU_SIZE = 64;
constexpr size_t NODE_CAPACITY = 60;
constexpr size_t MAX_PENDING = 4;
constexpr size_t FORWARD_QUEUE_SIZE = 16;
constexpr size_t RX_QUEUE_SIZE = 16;
constexpr uint32_t SERIAL_WRITE_WAIT_MS = 50;
constexpr uint32_t MAX_PULSE_MS = 600000;
constexpr uint32_t MAX_WATCHDOG_MS = 60000;
constexpr uint32_t DEFAULT_STATUS_INTERVAL_MS = 5000;
constexpr uint32_t MIN_STATUS_INTERVAL_MS = 2000;
constexpr uint32_t MAX_STATUS_INTERVAL_MS = 60000;
constexpr uint32_t BEACON_JITTER_MAX_MS = 1500;
constexpr uint32_t OFFLINE_TIMEOUT_MS = 20000;
constexpr uint32_t RETRY_BASE_MS = 300;
constexpr uint8_t MAX_RETRIES = 3;
constexpr char PREFS_NAMESPACE[] = "ssrmesh";
constexpr char KEY_ROLE[] = "role";
constexpr char KEY_DEVICE_ID[] = "device_id";
constexpr char KEY_MOTEL_ID[] = "motel_id";
constexpr char KEY_CHANNEL[] = "channel";
constexpr char KEY_NETWORK_KEY[] = "net_key";
constexpr char KEY_STATUS_INTERVAL_MS[] = "status_ms";

#if defined(DEBUG_ALLOW_SRC)
#error "DEBUG_ALLOW_SRC is prohibited in release firmware"
#endif

enum class Role : uint8_t { LOCAL, MASTER, NODE };
struct ReceivedFrame {
  uint8_t data[MAX_MESH_SIZE];
  uint16_t length;
  int8_t rssi;
};
struct ReplayEntry {
  uint32_t srcId = 0;
  uint32_t bootId = 0;
  uint32_t msgId = 0;
  uint32_t usedAt = 0;
  bool used = false;
};
struct Neighbor {
  uint32_t deviceId = 0;
  uint8_t nextHops = 0;
  uint8_t state = 0;
  int8_t rssi = 0;
  uint32_t seenAt = 0;
  bool used = false;
  bool online = false;
};
struct PendingCommand {
  bool used = false;
  uint32_t dstId = 0;
  uint32_t msgId = 0;
  uint8_t ttl = 0;
  uint8_t estimatedHops = 1;
  uint8_t attempt = 0;
  uint32_t dueAt = 0;
  JsonDocument payload;
};
struct DeferredForward {
  bool used = false;
  uint32_t dueAt = 0;
  ReceivedFrame frame;
};

Preferences preferences;
Role role = Role::LOCAL;
uint32_t deviceId = 0;
uint32_t motelId = 0;
uint32_t bootId = 0;
uint32_t messageSeq = 1;
uint32_t statusIntervalMs = DEFAULT_STATUS_INTERVAL_MS;
uint8_t channel = 1;
uint8_t networkKey[KEY_LENGTH] = {};
bool provisioned = false;
char inputBuffer[MAX_LINE_LENGTH + 1];
size_t inputLength = 0;
bool discardingInput = false;
bool ssrState = false;
bool pulseActive = false;
uint32_t pulseStartedMs = 0;
uint32_t pulseDurationMs = 0;
uint32_t watchdogMs = 0;
uint32_t lastHostActivityMs = 0;
uint32_t nextBeaconAt = 0;
const char* fault = "";
ReplayEntry replayCache[LRU_SIZE];
uint32_t replayClock = 0;
Neighbor neighbors[NODE_CAPACITY];
PendingCommand pendingTable[MAX_PENDING];
DeferredForward deferredForward[FORWARD_QUEUE_SIZE];
uint8_t forwardHead = 0;
uint8_t forwardTail = 0;
ReceivedFrame receivedFrames[RX_QUEUE_SIZE];
volatile uint8_t receiveHead = 0;
volatile uint8_t receiveTail = 0;
volatile uint32_t rxOverflowCount = 0;
const uint8_t broadcastMac[6] = {0xff, 0xff, 0xff, 0xff, 0xff, 0xff};

bool hasElapsed(const uint32_t now, const uint32_t startedAt, const uint32_t duration) {
  return static_cast<uint32_t>(now - startedAt) >= duration;
}

bool deadlineReached(const uint32_t now, const uint32_t deadline) {
  return static_cast<int32_t>(now - deadline) >= 0;
}

uint32_t jitter(const uint32_t low, const uint32_t high) {
  return low + static_cast<uint32_t>(esp_random() % (high - low + 1));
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

void sendJsonResponse(const bool ok, const char* error = nullptr, const char* action = nullptr,
                      const uint32_t correlation = 0, const JsonObjectConst remoteStatus = JsonObjectConst(),
                      const uint32_t target = 0) {
  JsonDocument response;
  response["ok"] = ok;
  response["ssr"] = remoteStatus.isNull() ? (ssrState ? 1 : 0) : remoteStatus["ssr"];
  response["pulse_active"] = remoteStatus.isNull() ? pulseActive : remoteStatus["pulse_active"];
  response["watchdog_ms"] = remoteStatus.isNull() ? watchdogMs : remoteStatus["watchdog_ms"];
  response["uptime_ms"] = millis();
  response["fault"] = remoteStatus.isNull() ? fault : remoteStatus["fault"];
  response["rx_overflow_count"] = rxOverflowCount;
  response["role"] = role == Role::MASTER ? "MASTER" : (role == Role::NODE ? "NODE" : "LOCAL");
  response["device_id"] = deviceId;
  if (!remoteStatus.isNull()) {
    response["target"] = remoteStatus["target"];
    response["rssi"] = remoteStatus["rssi"];
    response["hops"] = remoteStatus["hops"];
  } else if (target != 0) {
    response["target"] = target;
  }
  if (action != nullptr) response["action"] = action;
  if (correlation != 0) response["msg_id"] = correlation;
  if (error != nullptr) response["error"] = error;
  serializeJson(response, Serial);
  Serial.write('\n');
}

void recordHostActivity(const uint32_t now) {
  lastHostActivityMs = now;
}

int32_t readIntegerField(const JsonDocument& document, const char* field, const int32_t minimum,
                         const int32_t maximum, bool& valid) {
  const JsonVariantConst value = document[field];
  if (!value.is<int32_t>()) {
    valid = false;
    return 0;
  }
  const int32_t integer = value.as<int32_t>();
  valid = integer >= minimum && integer <= maximum;
  return valid ? integer : 0;
}

const char* readStringField(const JsonDocument& document, const char* field, size_t& length) {
  const JsonVariantConst value = document[field];
  if (!value.is<const char*>()) {
    length = 0;
    return nullptr;
  }
  const char* text = value.as<const char*>();
  length = strlen(text);
  return text;
}

bool hasExactFields(const JsonObjectConst object, std::initializer_list<const char*> names) {
  if (object.size() != names.size()) return false;
  for (const char* name : names) {
    if (object[name].isNull()) return false;
  }
  return true;
}

bool decodeHex(const char* text, uint8_t* output, const size_t outputLength) {
  if (strlen(text) != outputLength * 2) return false;
  for (size_t index = 0; index < outputLength; ++index) {
    auto nibble = [](const char value) -> int {
      if (value >= '0' && value <= '9') return value - '0';
      if (value >= 'a' && value <= 'f') return value - 'a' + 10;
      if (value >= 'A' && value <= 'F') return value - 'A' + 10;
      return -1;
    };
    const int high = nibble(text[index * 2]);
    const int low = nibble(text[index * 2 + 1]);
    if (high < 0 || low < 0) return false;
    output[index] = static_cast<uint8_t>((high << 4) | low);
  }
  return true;
}

bool loadProvisioning() {
  if (!preferences.begin(PREFS_NAMESPACE, true)) return false;
  String roleText = preferences.getString(KEY_ROLE, "LOCAL");
  String deviceText = preferences.getString(KEY_DEVICE_ID, "");
  motelId = preferences.getUInt(KEY_MOTEL_ID, 0);
  channel = static_cast<uint8_t>(preferences.getUChar(KEY_CHANNEL, 0));
  const size_t keySize = preferences.getBytesLength(KEY_NETWORK_KEY);
  if (keySize == KEY_LENGTH) preferences.getBytes(KEY_NETWORK_KEY, networkKey, KEY_LENGTH);
  statusIntervalMs = preferences.getUInt(KEY_STATUS_INTERVAL_MS, DEFAULT_STATUS_INTERVAL_MS);
  if (statusIntervalMs < MIN_STATUS_INTERVAL_MS || statusIntervalMs > MAX_STATUS_INTERVAL_MS) {
    statusIntervalMs = DEFAULT_STATUS_INTERVAL_MS;
  }
  preferences.end();
  if (roleText == "MASTER") role = Role::MASTER;
  else if (roleText == "NODE") role = Role::NODE;
  else role = Role::LOCAL;
  deviceText.trim();
  deviceId = strtoul(deviceText.c_str(), nullptr, 10);
  provisioned = role != Role::LOCAL && deviceId != 0 && motelId != 0 && channel >= 1 && channel <= 14 &&
                keySize == KEY_LENGTH;
  if (role == Role::LOCAL) provisioned = false;
  return provisioned;
}

bool saveProvisioning(const char* roleText, const char* idText, const uint32_t motel,
                      const uint8_t radioChannel, const uint8_t* key) {
  if (!preferences.begin(PREFS_NAMESPACE, false)) return false;
  const bool ok = preferences.putString(KEY_ROLE, roleText) == strlen(roleText) &&
                  preferences.putString(KEY_DEVICE_ID, idText) == strlen(idText) &&
                  preferences.putUInt(KEY_MOTEL_ID, motel) == sizeof(motel) &&
                  preferences.putUChar(KEY_CHANNEL, radioChannel) == sizeof(radioChannel) &&
                  preferences.putBytes(KEY_NETWORK_KEY, key, KEY_LENGTH) == KEY_LENGTH;
  preferences.end();
  return ok;
}

bool saveStatusInterval(const uint32_t ms) {
  if (ms < MIN_STATUS_INTERVAL_MS || ms > MAX_STATUS_INTERVAL_MS) return false;
  if (!preferences.begin(PREFS_NAMESPACE, false)) return false;
  const bool ok = preferences.putUInt(KEY_STATUS_INTERVAL_MS, ms) == sizeof(ms);
  preferences.end();
  if (ok) statusIntervalMs = ms;
  return ok;
}

uint32_t offlineTimeoutMs() {
  const uint64_t configured = static_cast<uint64_t>(statusIntervalMs) * 4;
  return static_cast<uint32_t>(max<uint64_t>(OFFLINE_TIMEOUT_MS, configured));
}

const char* meshMessageType(const JsonDocument& envelope) {
  const char* type = envelope["type"] | "";
  if (type[0] != '\0') return type;
  return envelope["msg_type"] | "";
}

bool calculateTag(const JsonDocument& envelope, uint8_t tag[TAG_LENGTH]) {
  JsonDocument canonical;
  canonical["version"] = envelope["version"];
  canonical["type"] = meshMessageType(envelope);
  canonical["src_id"] = envelope["src_id"];
  canonical["dst_id"] = envelope["dst_id"];
  canonical["boot_id"] = envelope["boot_id"];
  canonical["msg_id"] = envelope["msg_id"];
  canonical["payload"] = envelope["payload"];
  uint8_t buffer[220];
  const size_t length = serializeJson(canonical, buffer, sizeof(buffer));
  if (length == 0 || length == sizeof(buffer)) return false;
  psa_key_attributes_t attributes = PSA_KEY_ATTRIBUTES_INIT;
  psa_set_key_usage_flags(&attributes, PSA_KEY_USAGE_SIGN_MESSAGE | PSA_KEY_USAGE_VERIFY_MESSAGE);
  psa_set_key_algorithm(&attributes, PSA_ALG_HMAC(PSA_ALG_SHA_256));
  psa_set_key_type(&attributes, PSA_KEY_TYPE_HMAC);
  mbedtls_svc_key_id_t keyId = 0;
  if (psa_import_key(&attributes, networkKey, KEY_LENGTH, &keyId) != PSA_SUCCESS) return false;
  size_t tagLength = 0;
  uint8_t digest[PSA_HASH_LENGTH(PSA_ALG_SHA_256)];
  const psa_status_t status = psa_mac_compute(keyId, PSA_ALG_HMAC(PSA_ALG_SHA_256), buffer, length,
                                                digest, sizeof(digest), &tagLength);
  psa_destroy_key(keyId);
  if (status != PSA_SUCCESS || tagLength < TAG_LENGTH) return false;
  memcpy(tag, digest, TAG_LENGTH);
  return true;
}

bool encodeTag(const uint8_t tag[TAG_LENGTH], char text[TAG_LENGTH * 2 + 1]) {
  constexpr char hex[] = "0123456789abcdef";
  for (size_t index = 0; index < TAG_LENGTH; ++index) {
    text[index * 2] = hex[tag[index] >> 4];
    text[index * 2 + 1] = hex[tag[index] & 0x0f];
  }
  text[TAG_LENGTH * 2] = '\0';
  return true;
}

bool verifyEnvelope(const JsonDocument& envelope) {
  if (!provisioned || !envelope.is<JsonObjectConst>()) return false;
  const JsonObjectConst object = envelope.as<JsonObjectConst>();
  const bool hasType = object["type"].is<const char*>();
  const bool hasMsgType = object["msg_type"].is<const char*>();
  if (hasType == hasMsgType) return false;
  if (object.size() != 10 || object["version"].isNull() || object["src_id"].isNull() ||
      object["dst_id"].isNull() || object["boot_id"].isNull() || object["msg_id"].isNull() ||
      object["ttl"].isNull() || object["hops"].isNull() || object["payload"].isNull() ||
      object["tag"].isNull()) return false;
  if (!envelope["version"].is<uint8_t>() || envelope["version"].as<uint8_t>() != 1) return false;
  const char* type = meshMessageType(envelope);
  if (strcmp(type, "BEACON") != 0 && strcmp(type, "CMD") != 0 && strcmp(type, "ACK") != 0) return false;
  if (!envelope["src_id"].is<uint32_t>() || envelope["src_id"].as<uint32_t>() == 0 ||
      !envelope["dst_id"].is<uint32_t>() || envelope["dst_id"].as<uint32_t>() == 0 ||
      !envelope["boot_id"].is<uint32_t>() || envelope["boot_id"].as<uint32_t>() == 0 ||
      !envelope["msg_id"].is<uint32_t>() || envelope["msg_id"].as<uint32_t>() == 0 ||
      !envelope["ttl"].is<uint8_t>() || envelope["ttl"].as<uint8_t>() > MAX_TTL ||
      !envelope["hops"].is<uint8_t>() || envelope["hops"].as<uint8_t>() > MAX_TTL ||
      !envelope["payload"].is<JsonObjectConst>() || !envelope["tag"].is<const char*>()) return false;
  uint8_t expected[TAG_LENGTH];
  uint8_t supplied[TAG_LENGTH];
  const char* suppliedText = envelope["tag"].as<const char*>();
  if (!calculateTag(envelope, expected) || !decodeHex(suppliedText, supplied, TAG_LENGTH)) return false;
  volatile uint8_t difference = 0;
  for (size_t index = 0; index < TAG_LENGTH; ++index) difference |= expected[index] ^ supplied[index];
  memset(expected, 0, sizeof(expected));
  memset(supplied, 0, sizeof(supplied));
  return difference == 0;
}

bool isDuplicateOrRemember(const JsonDocument& envelope) {
  const uint32_t src = envelope["src_id"].as<uint32_t>();
  const uint32_t boot = envelope["boot_id"].as<uint32_t>();
  const uint32_t id = envelope["msg_id"].as<uint32_t>();
  const uint32_t now = ++replayClock;
  size_t oldest = 0;
  for (size_t index = 0; index < LRU_SIZE; ++index) {
    if (replayCache[index].used && replayCache[index].srcId == src && replayCache[index].bootId == boot &&
        replayCache[index].msgId == id) {
      replayCache[index].usedAt = now;
      return true;
    }
    if (!replayCache[index].used) {
      replayCache[index] = {src, boot, id, now, true};
      return false;
    }
    if (replayCache[index].usedAt < replayCache[oldest].usedAt) oldest = index;
  }
  replayCache[oldest] = {src, boot, id, now, true};
  return false;
}

uint32_t nextMessageId() {
  do {
    ++messageSeq;
  } while (messageSeq == 0);
  return messageSeq;
}

bool createEnvelope(JsonDocument& envelope, const char* type, const uint32_t destination,
                    const JsonDocument& payload, const uint8_t ttl, const uint32_t id = 0,
                    const uint8_t hops = 0) {
  envelope.clear();
  envelope["version"] = 1;
  envelope["type"] = type;
  envelope["src_id"] = deviceId;
  envelope["dst_id"] = destination;
  envelope["boot_id"] = bootId;
  envelope["msg_id"] = id == 0 ? nextMessageId() : id;
  envelope["ttl"] = ttl;
  envelope["hops"] = hops;
  envelope["payload"] = payload;
  uint8_t tag[TAG_LENGTH];
  char text[TAG_LENGTH * 2 + 1];
  if (!calculateTag(envelope, tag)) return false;
  encodeTag(tag, text);
  envelope["tag"] = text;
  memset(tag, 0, sizeof(tag));
  return true;
}

bool sendEnvelope(const JsonDocument& envelope) {
  uint8_t buffer[MAX_MESH_SIZE];
  const size_t length = serializeJson(envelope, buffer, sizeof(buffer));
  return length > 0 && length < sizeof(buffer) && esp_now_send(broadcastMac, buffer, length) == ESP_OK;
}

Neighbor* findNeighbor(const uint32_t id) {
  for (Neighbor& neighbor : neighbors) if (neighbor.used && neighbor.deviceId == id) return &neighbor;
  return nullptr;
}

void sendNodeUpdate(const Neighbor& neighbor) {
  JsonDocument event;
  event["event"] = "NODE_UPDATE";
  event["device_id"] = neighbor.deviceId;
  event["online"] = neighbor.online;
  event["ssr"] = neighbor.state;
  event["rssi"] = neighbor.rssi;
  event["hops"] = neighbor.nextHops;
  serializeJson(event, Serial);
  Serial.write('\n');
}

void observeNeighbor(const JsonDocument& envelope, const int8_t rssi) {
  const uint32_t id = envelope["src_id"].as<uint32_t>();
  if (id == 0 || id == deviceId) return;
  Neighbor* neighbor = findNeighbor(id);
  const bool discovered = neighbor == nullptr;
  if (neighbor == nullptr) {
    for (Neighbor& candidate : neighbors) {
      if (!candidate.used) {
        neighbor = &candidate;
        break;
      }
    }
  }
  if (neighbor == nullptr) return;
  const uint8_t hops = envelope["hops"].as<uint8_t>();
  const uint8_t state = envelope["payload"]["ssr"] | 0;
  const bool changed = discovered || !neighbor->online || neighbor->state != state || neighbor->nextHops != hops;
  neighbor->used = true;
  neighbor->deviceId = id;
  neighbor->nextHops = hops;
  neighbor->state = state;
  neighbor->rssi = rssi;
  neighbor->seenAt = millis();
  neighbor->online = true;
  if (role == Role::MASTER && changed) sendNodeUpdate(*neighbor);
}

bool validBeaconPayload(const JsonObjectConst payload) {
  return hasExactFields(payload, {"role", "motel_id", "ssr", "fault"}) &&
         payload["role"].is<const char*>() &&
         (strcmp(payload["role"].as<const char*>(), "MASTER") == 0 ||
          strcmp(payload["role"].as<const char*>(), "NODE") == 0) &&
         payload["motel_id"].is<uint32_t>() && payload["motel_id"].as<uint32_t>() != 0 &&
         payload["ssr"].is<uint8_t>() && payload["ssr"].as<uint8_t>() <= 1 &&
         payload["fault"].is<const char*>();
}

bool validAckPayload(const JsonObjectConst payload) {
  if (!payload["accepted"].is<bool>() || !payload["ref_msg_id"].is<uint32_t>() ||
      payload["ref_msg_id"].as<uint32_t>() == 0 || !payload["ssr"].is<uint8_t>() ||
      payload["ssr"].as<uint8_t>() > 1 || !payload["pulse_active"].is<bool>() ||
      !payload["watchdog_ms"].is<uint32_t>() || !payload["fault"].is<const char*>()) return false;
  return payload["accepted"].as<bool>()
             ? hasExactFields(payload, {"accepted", "ref_msg_id", "ssr", "pulse_active", "watchdog_ms", "fault"})
             : hasExactFields(payload, {"accepted", "ref_msg_id", "ssr", "pulse_active", "watchdog_ms", "fault",
                                       "error"}) &&
                   payload["error"].is<const char*>();
}

bool validOperation(const JsonObjectConst payload, const char*& operation) {
  if (!payload["cmd"].is<const char*>()) return false;
  operation = payload["cmd"].as<const char*>();
  if (strcmp(operation, "STATUS") == 0) return hasExactFields(payload, {"cmd"});
  if (strcmp(operation, "SET") == 0) {
    return hasExactFields(payload, {"cmd", "state"}) && payload["state"].is<uint8_t>() &&
           payload["state"].as<uint8_t>() <= 1;
  }
  if (strcmp(operation, "PULSE") == 0) {
    return hasExactFields(payload, {"cmd", "ms"}) && payload["ms"].is<uint32_t>() &&
           payload["ms"].as<uint32_t>() >= 1 && payload["ms"].as<uint32_t>() <= MAX_PULSE_MS;
  }
  if (strcmp(operation, "WATCHDOG") == 0) {
    return hasExactFields(payload, {"cmd", "ms"}) && payload["ms"].is<uint32_t>() &&
           payload["ms"].as<uint32_t>() <= MAX_WATCHDOG_MS;
  }
  if (strcmp(operation, "SET_INTERVAL") == 0) {
    return hasExactFields(payload, {"cmd", "ms"}) && payload["ms"].is<uint32_t>() &&
           payload["ms"].as<uint32_t>() >= MIN_STATUS_INTERVAL_MS &&
           payload["ms"].as<uint32_t>() <= MAX_STATUS_INTERVAL_MS;
  }
  return false;
}

bool applyNodeOperation(const JsonObjectConst payload, const char*& error) {
  const char* operation = nullptr;
  if (!validOperation(payload, operation)) {
    error = "invalid payload";
    return false;
  }
  const uint32_t now = millis();
  recordHostActivity(now);
  if (strcmp(operation, "STATUS") == 0) return true;
  if (strcmp(operation, "SET") == 0) {
    if (pulseActive) {
      error = "pulse is active";
      return false;
    }
    setSsrState(payload["state"].as<uint8_t>() == 1);
  } else if (strcmp(operation, "PULSE") == 0) {
    if (pulseActive) {
      error = "pulse already active";
      return false;
    }
    pulseActive = true;
    pulseStartedMs = now;
    pulseDurationMs = payload["ms"].as<uint32_t>();
    fault = "";
    setSsrState(true);
  } else if (strcmp(operation, "WATCHDOG") == 0) {
    watchdogMs = payload["ms"].as<uint32_t>();
  } else if (!saveStatusInterval(payload["ms"].as<uint32_t>())) {
    error = "NVS write failed";
    return false;
  }
  return true;
}

void sendAck(const JsonDocument& command, const bool ok, const char* error) {
  JsonDocument payload;
  payload["accepted"] = ok;
  payload["ref_msg_id"] = command["msg_id"];
  payload["ssr"] = ssrState ? 1 : 0;
  payload["pulse_active"] = pulseActive;
  payload["watchdog_ms"] = watchdogMs;
  payload["fault"] = fault;
  if (!ok && error != nullptr) payload["error"] = error;
  JsonDocument ack;
  if (createEnvelope(ack, "ACK", command["src_id"].as<uint32_t>(), payload, MAX_TTL)) sendEnvelope(ack);
}

void handleAuthenticatedEnvelope(const ReceivedFrame& frame) {
  JsonDocument envelope;
  if (deserializeJson(envelope, frame.data, frame.length) || !verifyEnvelope(envelope)) return;
  const char* type = meshMessageType(envelope);
  const uint32_t destination = envelope["dst_id"].as<uint32_t>();
  if (isDuplicateOrRemember(envelope)) return;
  observeNeighbor(envelope, frame.rssi);
  const JsonObjectConst payload = envelope["payload"].as<JsonObjectConst>();
  if ((strcmp(type, "BEACON") == 0 && !validBeaconPayload(payload)) ||
      (strcmp(type, "ACK") == 0 && !validAckPayload(payload))) return;
  if (strcmp(type, "CMD") == 0 && role == Role::NODE &&
      (destination == deviceId || destination == motelId)) {
    const char* error = nullptr;
    const bool accepted = applyNodeOperation(envelope["payload"].as<JsonObjectConst>(), error);
    if (destination == deviceId) sendAck(envelope, accepted, error);
    if (destination != motelId) return;
  }
  if (strcmp(type, "ACK") == 0 && destination == deviceId && role == Role::MASTER) {
    const uint32_t ref = envelope["payload"]["ref_msg_id"] | 0;
    const uint32_t source = envelope["src_id"].as<uint32_t>();
    for (PendingCommand& pending : pendingTable) {
      if (!pending.used || source != pending.dstId || ref != pending.msgId) continue;
      const uint32_t id = pending.msgId;
      pending.used = false;
      const bool accepted = envelope["payload"]["accepted"] | false;
      JsonDocument remoteStatus;
      remoteStatus["target"] = source;
      remoteStatus["ssr"] = envelope["payload"]["ssr"];
      remoteStatus["pulse_active"] = envelope["payload"]["pulse_active"];
      remoteStatus["watchdog_ms"] = envelope["payload"]["watchdog_ms"];
      remoteStatus["fault"] = envelope["payload"]["fault"];
      remoteStatus["rssi"] = frame.rssi;
      remoteStatus["hops"] = envelope["hops"];
      sendJsonResponse(accepted, accepted ? nullptr : (envelope["payload"]["error"] | "ACK rejected"),
                       "ACK", id, remoteStatus.as<JsonObjectConst>());
      break;
    }
    return;
  }
  if (destination == deviceId) return;
  if (envelope["ttl"].as<uint8_t>() == 0 || role == Role::LOCAL) return;
  const uint8_t next = static_cast<uint8_t>((forwardHead + 1) % FORWARD_QUEUE_SIZE);
  if (next == forwardTail) return;
  DeferredForward& deferred = deferredForward[forwardHead];
  deferred.used = true;
  deferred.dueAt = millis() + jitter(5, 25);
  deferred.frame = frame;
  forwardHead = next;
}

void onReceive(const esp_now_recv_info_t* info, const uint8_t* data, int length) {
  if (data == nullptr || length <= 0 || static_cast<size_t>(length) > MAX_MESH_SIZE || !provisioned) return;
  const uint8_t next = static_cast<uint8_t>((receiveHead + 1) % RX_QUEUE_SIZE);
  if (next == receiveTail) {
    rxOverflowCount = rxOverflowCount + 1;
    return;
  }
  ReceivedFrame& target = receivedFrames[receiveHead];
  memcpy(target.data, data, static_cast<size_t>(length));
  target.length = static_cast<uint16_t>(length);
  target.rssi = info != nullptr ? info->rx_ctrl->rssi : -90;
  receiveHead = next;
}

bool startRadio() {
  if (!provisioned) return false;
  WiFi.mode(WIFI_STA);
  if (esp_wifi_set_ps(WIFI_PS_NONE) != ESP_OK) return false;
  // Mains-powered nodes avoid modem sleep and RX jitter in ESP-NOW.
  WiFi.setChannel(channel);
  constexpr uint8_t attempts = 3;
  for (uint8_t attempt = 0; attempt < attempts; ++attempt) {
    esp_now_deinit();
    if (esp_now_init() == ESP_OK && esp_now_register_recv_cb(onReceive) == ESP_OK) {
      esp_now_peer_info_t peer = {};
      memcpy(peer.peer_addr, broadcastMac, 6);
      peer.channel = channel;
      peer.ifidx = WIFI_IF_STA;
      peer.encrypt = false;
      if (esp_now_is_peer_exist(broadcastMac) || esp_now_add_peer(&peer) == ESP_OK) return true;
    }
    if (attempt + 1 < attempts) {
      delay(static_cast<uint32_t>(10UL << attempt));
      esp_task_wdt_reset();
    }
  }
  return false;
}

bool sendBeacon() {
  JsonDocument payload;
  payload["role"] = role == Role::MASTER ? "MASTER" : "NODE";
  payload["motel_id"] = motelId;
  payload["ssr"] = ssrState ? 1 : 0;
  payload["fault"] = fault;
  JsonDocument envelope;
  if (!createEnvelope(envelope, "BEACON", motelId, payload, MAX_TTL)) return false;
  return sendEnvelope(envelope);
}

uint8_t estimatedHops(const uint32_t destination) {
  Neighbor* neighbor = findNeighbor(destination);
  if (neighbor != nullptr && neighbor->online) return max<uint8_t>(1, neighbor->nextHops);
  return MAX_TTL;
}

bool startRemoteCommand(const JsonDocument& command, const char*& error) {
  if (role != Role::MASTER || !provisioned) {
    error = "MASTER role required";
    return false;
  }
  bool valid = false;
  const uint32_t destination = static_cast<uint32_t>(readIntegerField(command, "target", 1,
                                                                      static_cast<int32_t>(0x7fffffff), valid));
  if (!valid || findNeighbor(destination) == nullptr) {
    error = "target is not a known node";
    return false;
  }
  PendingCommand* pending = nullptr;
  for (PendingCommand& slot : pendingTable) {
    if (slot.used && slot.dstId == destination) {
      error = "command pending for target";
      return false;
    }
    if (pending == nullptr && !slot.used) pending = &slot;
  }
  if (pending == nullptr) {
    error = "pending command table full";
    return false;
  }
  JsonDocument payload;
  const char* operation = nullptr;
  const char* cmd = command["cmd"].as<const char*>();
  payload["cmd"] = cmd;
  if (strcmp(cmd, "SET") == 0) payload["state"] = command["state"];
  else if (strcmp(cmd, "PULSE") == 0 || strcmp(cmd, "WATCHDOG") == 0) payload["ms"] = command["ms"];
  if (!validOperation(payload.as<JsonObjectConst>(), operation)) {
    error = "invalid command payload";
    return false;
  }
  JsonDocument envelope;
  pending->used = true;
  pending->dstId = destination;
  pending->msgId = nextMessageId();
  pending->ttl = MAX_TTL;
  pending->estimatedHops = estimatedHops(destination);
  pending->attempt = 0;
  pending->dueAt = millis() + RETRY_BASE_MS * pending->estimatedHops;
  pending->payload.set(payload);
  if (!createEnvelope(envelope, "CMD", destination, payload, pending->ttl, pending->msgId)) {
    pending->used = false;
    error = "envelope creation failed";
    return false;
  }
  sendJsonResponse(true, nullptr, "PENDING", pending->msgId, JsonObjectConst(), destination);
  sendEnvelope(envelope);
  return true;
}

void processPendingCommand() {
  const uint32_t now = millis();
  for (PendingCommand& pending : pendingTable) {
    if (!pending.used || !deadlineReached(now, pending.dueAt)) continue;
    if (pending.attempt >= MAX_RETRIES) {
      const uint32_t id = pending.msgId;
      const uint32_t target = pending.dstId;
      pending.used = false;
      sendJsonResponse(false, "command timeout", "TIMEOUT", id, JsonObjectConst(), target);
      continue;
    }
    ++pending.attempt;
    const uint32_t backoff = 300UL << (pending.attempt - 1);
    const uint32_t jittered = jitter(backoff * 80 / 100, backoff * 120 / 100);
    pending.dueAt = now + RETRY_BASE_MS * pending.estimatedHops + jittered;
    JsonDocument envelope;
    if (createEnvelope(envelope, "CMD", pending.dstId, pending.payload, pending.ttl, pending.msgId)) {
      sendEnvelope(envelope);
    }
  }
}

bool writeSerialChunk(const char* data, const size_t length) {
  size_t offset = 0;
  while (offset < length) {
    size_t available = Serial.availableForWrite();
    if (available == 0) {
      const uint32_t startedAt = millis();
      while (Serial.availableForWrite() == 0 && !hasElapsed(millis(), startedAt, SERIAL_WRITE_WAIT_MS)) {
        delay(1);
      }
      available = Serial.availableForWrite();
      if (available == 0) return false;
    }
    const size_t written = Serial.write(reinterpret_cast<const uint8_t*>(data + offset),
                                       min(available, length - offset));
    if (written == 0) return false;
    offset += written;
  }
  return true;
}

void sendNodeList() {
  constexpr char prefix[] = "{\"ok\":true,\"nodes\":[";
  if (!writeSerialChunk(prefix, sizeof(prefix) - 1)) return;
  bool first = true;
  for (const Neighbor& neighbor : neighbors) {
    if (!neighbor.used) continue;
    JsonDocument node;
    node["device_id"] = neighbor.deviceId;
    node["online"] = neighbor.online;
    node["ssr"] = neighbor.state;
    node["hops"] = neighbor.nextHops;
    node["rssi"] = neighbor.rssi;
    char buffer[160];
    const size_t length = serializeJson(node, buffer, sizeof(buffer));
    if (length == 0 || length >= sizeof(buffer) ||
        (!first && !writeSerialChunk(",", 1)) || !writeSerialChunk(buffer, length)) {
      return;
    }
    first = false;
  }
  writeSerialChunk("]}\n", 3);
}

void sendNodeInfo() {
  JsonDocument response;
  response["ok"] = true;
  response["provisioned"] = provisioned;
  response["role"] = role == Role::MASTER ? "MASTER" : (role == Role::NODE ? "NODE" : "LOCAL");
  response["device_id"] = deviceId;
  response["motel_id"] = motelId;
  response["channel"] = channel;
  response["boot_id"] = bootId;
  response["msg_id"] = messageSeq;
  response["rx_overflow_count"] = rxOverflowCount;
  serializeJson(response, Serial);
  Serial.write('\n');
}

bool provisionFromCommand(const JsonDocument& command, const char*& error) {
  if (!hasExactFields(command.as<JsonObjectConst>(),
                      {"cmd", "role", "device_id", "motel_id", "channel", "network_key"})) {
    error = "invalid provisioning fields";
    return false;
  }
  size_t roleLength = 0, keyLength = 0;
  const char* roleText = readStringField(command, "role", roleLength);
  const char* keyText = readStringField(command, "network_key", keyLength);
  if (roleText == nullptr || (strcmp(roleText, "MASTER") != 0 && strcmp(roleText, "NODE") != 0) ||
      !command["device_id"].is<const char*>() || keyText == nullptr || keyLength != KEY_LENGTH * 2) {
    error = "invalid provisioning fields";
    return false;
  }
  const char* idText = command["device_id"].as<const char*>();
  const char* end = nullptr;
  const unsigned long id = strtoul(idText, &const_cast<char*&>(end), 10);
  bool validMotel = false, validChannel = false;
  const uint32_t motel = static_cast<uint32_t>(readIntegerField(command, "motel_id", 1, 0x7fffffff, validMotel));
  const uint32_t configuredChannel = static_cast<uint32_t>(readIntegerField(command, "channel", 1, 14,
                                                                              validChannel));
  uint8_t key[KEY_LENGTH];
  if (id == 0 || id > 0x7fffffffUL || end == idText || *end != '\0' || !validMotel || !validChannel ||
      !decodeHex(keyText, key, KEY_LENGTH)) {
    error = "invalid provisioning values";
    memset(key, 0, sizeof(key));
    return false;
  }
  if (!saveProvisioning(roleText, idText, motel, static_cast<uint8_t>(configuredChannel), key)) {
    memset(key, 0, sizeof(key));
    error = "NVS write failed";
    return false;
  }
  memset(key, 0, sizeof(key));
  loadProvisioning();
  return true;
}

void dispatchLocalCommand(const JsonDocument& command, const char* cmd) {
  bool valid = false;
  const uint32_t now = millis();
  if (strcmp(cmd, "SET") == 0) {
    const int32_t state = readIntegerField(command, "state", 0, 1, valid);
    if (!valid) return sendJsonResponse(false, "state must be 0 or 1");
    if (pulseActive) return sendJsonResponse(false, "pulse is active");
    recordHostActivity(now);
    setSsrState(state == 1);
  } else if (strcmp(cmd, "PULSE") == 0) {
    const int32_t duration = readIntegerField(command, "ms", 1, MAX_PULSE_MS, valid);
    if (!valid) return sendJsonResponse(false, "ms must be 1..600000");
    if (pulseActive) return sendJsonResponse(false, "pulse already active");
    recordHostActivity(now);
    pulseActive = true;
    pulseStartedMs = now;
    pulseDurationMs = duration;
    fault = "";
    setSsrState(true);
  } else if (strcmp(cmd, "WATCHDOG") == 0) {
    const int32_t duration = readIntegerField(command, "ms", 0, MAX_WATCHDOG_MS, valid);
    if (!valid) return sendJsonResponse(false, "ms must be 0..60000");
    recordHostActivity(now);
    watchdogMs = duration;
  }
  sendJsonResponse(true);
}

void dispatchCommand(const char* line) {
  JsonDocument command;
  if (deserializeJson(command, line)) return sendJsonResponse(false, "malformed JSON");
  if (!command.is<JsonObject>()) return sendJsonResponse(false, "command must be an object");
  if (!command["cmd"].is<const char*>()) return sendJsonResponse(false, "cmd must be a string");
  const char* cmd = command["cmd"].as<const char*>();
  if (strcmp(cmd, "SET_INTERVAL") == 0) {
    bool valid = false;
    const uint32_t ms = static_cast<uint32_t>(readIntegerField(
        command, "ms", MIN_STATUS_INTERVAL_MS, MAX_STATUS_INTERVAL_MS, valid));
    if (!hasExactFields(command.as<JsonObjectConst>(), {"cmd", "ms"}) || !valid) {
      return sendJsonResponse(false, "ms must be 2000..60000");
    }
    if (!saveStatusInterval(ms)) return sendJsonResponse(false, "NVS write failed");
    if (role == Role::MASTER && provisioned) {
      JsonDocument payload;
      payload["cmd"] = "SET_INTERVAL";
      payload["ms"] = ms;
      JsonDocument envelope;
      if (!createEnvelope(envelope, "CMD", motelId, payload, MAX_TTL) || !sendEnvelope(envelope)) {
        return sendJsonResponse(false, "mesh config send failed", "SET_INTERVAL");
      }
    }
    sendJsonResponse(true, nullptr, "SET_INTERVAL");
    return;
  }
  if (strcmp(cmd, "PROVISION") == 0) {
    const char* error = nullptr;
    if (provisioned) return sendJsonResponse(false, "device already provisioned");
    if (!provisionFromCommand(command, error)) return sendJsonResponse(false, error);
    if (!startRadio()) return sendJsonResponse(false, "radio start failed");
    sendJsonResponse(true, nullptr, "PROVISIONED");
    return;
  }
  if (strcmp(cmd, "NODE_INFO") == 0) return sendNodeInfo();
  if (strcmp(cmd, "NODES") == 0) {
    if (role != Role::MASTER) return sendJsonResponse(false, "MASTER role required");
    return sendNodeList();
  }
  const uint32_t now = millis();
  if (strcmp(cmd, "PING") == 0 || strcmp(cmd, "STATUS") == 0) {
    if (role == Role::MASTER && !command["target"].isNull()) {
      const char* error = nullptr;
      if (!startRemoteCommand(command, error)) sendJsonResponse(false, error);
      return;
    }
    recordHostActivity(now);
    sendJsonResponse(true);
    return;
  }
  if (strcmp(cmd, "SET") == 0 || strcmp(cmd, "PULSE") == 0 || strcmp(cmd, "WATCHDOG") == 0) {
    if (!command["target"].isNull()) {
      const char* error = nullptr;
      if (!startRemoteCommand(command, error)) sendJsonResponse(false, error);
      return;
    }
    if (role == Role::MASTER) return sendJsonResponse(false, "target required for MASTER");
    dispatchLocalCommand(command, cmd);
    return;
  }
  sendJsonResponse(false, "unknown command");
}

void processSerial() {
  while (Serial.available() > 0) {
    const int value = Serial.read();
    if (value < 0) return;
    const char incoming = static_cast<char>(value);
    if (incoming == '\n') {
      if (!discardingInput) {
        inputBuffer[inputLength] = '\0';
        dispatchCommand(inputBuffer);
      } else {
        sendJsonResponse(false, "line too long");
        discardingInput = false;
      }
      inputLength = 0;
      return;
    }
    if (incoming == '\r') continue;
    if (discardingInput) continue;
    if (inputLength >= MAX_LINE_LENGTH) {
      discardingInput = true;
      inputLength = 0;
      continue;
    }
    inputBuffer[inputLength++] = incoming;
  }
}

void processRadio() {
  while (receiveTail != receiveHead) {
    ReceivedFrame frame;
    frame = receivedFrames[receiveTail];
    receiveTail = static_cast<uint8_t>((receiveTail + 1) % RX_QUEUE_SIZE);
    handleAuthenticatedEnvelope(frame);
  }
  while (forwardTail != forwardHead) {
    DeferredForward& deferred = deferredForward[forwardTail];
    if (deferred.used && deadlineReached(millis(), deferred.dueAt)) {
      deferred.used = false;
      forwardTail = static_cast<uint8_t>((forwardTail + 1) % FORWARD_QUEUE_SIZE);
      JsonDocument envelope;
      if (deserializeJson(envelope, deferred.frame.data, deferred.frame.length) == DeserializationError::Ok &&
          verifyEnvelope(envelope) && envelope["ttl"].as<uint8_t>() > 0) {
        const uint8_t ttl = envelope["ttl"].as<uint8_t>();
        envelope["ttl"] = static_cast<uint8_t>(ttl - 1);
        envelope["hops"] = static_cast<uint8_t>(envelope["hops"].as<uint8_t>() + 1);
        sendEnvelope(envelope);
      }
      continue;
    }
    break;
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

void processMeshTimers() {
  if (!provisioned) return;
  const uint32_t now = millis();
  if (role == Role::NODE && deadlineReached(now, nextBeaconAt)) {
    sendBeacon();
    nextBeaconAt = now + statusIntervalMs + jitter(0, BEACON_JITTER_MAX_MS);
  }
  if (role == Role::MASTER) {
    for (Neighbor& neighbor : neighbors) {
      if (neighbor.used && neighbor.online && hasElapsed(now, neighbor.seenAt, offlineTimeoutMs())) {
        neighbor.online = false;
        sendNodeUpdate(neighbor);
      }
    }
    processPendingCommand();
  }
}

}  // namespace

void setup() {
  digitalWrite(SSR_PIN, LOW);
  pinMode(SSR_PIN, OUTPUT);
  pinMode(STATUS_LED_PIN, OUTPUT);
  digitalWrite(STATUS_LED_PIN, HIGH);
  Serial.begin(115200);
  Serial.setRxBufferSize(1024);
  Serial.setTxTimeoutMs(0);
#if ESP_IDF_VERSION_MAJOR >= 5
  esp_task_wdt_config_t watchdogConfig = {
      .timeout_ms = 10000,
      .idle_core_mask = 0,
      .trigger_panic = true,
  };
  esp_task_wdt_init(&watchdogConfig);
#else
  esp_task_wdt_init(10, true);
#endif
  esp_task_wdt_add(nullptr);
  lastHostActivityMs = millis();
  bootId = esp_random();
  if (bootId == 0) bootId = 1;
  if (psa_crypto_init() != PSA_SUCCESS) fault = "crypto initialization failed";
  loadProvisioning();
  if (provisioned && !startRadio()) fault = "radio initialization failed";
  nextBeaconAt = millis() + jitter(0, statusIntervalMs);
  updateStatusLed();
}

void loop() {
  esp_task_wdt_reset();
  processSerial();
  processRadio();
  processTimers();
  processMeshTimers();
}
