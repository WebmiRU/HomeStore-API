use reqwest::{blocking::Client, Url};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::time::Duration;

#[derive(Debug)]
pub struct Error {
    pub status: Option<u16>,
    pub message: String,
    pub committed: bool,
}
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.message)
    }
}
impl std::error::Error for Error {}
impl Error {
    pub fn local(message: impl Into<String>) -> Self {
        Self {
            status: None,
            message: message.into(),
            committed: false,
        }
    }
}

pub struct Api {
    client: Client,
    pub base: String,
    token: Option<String>,
    pub actor: i64,
    pub name: String,
}
fn safe_text(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).collect()
}
pub fn txt(v: &Value) -> String {
    v.as_str().map(safe_text).unwrap_or_default()
}
pub fn data(v: &Value) -> &Value {
    v.get("data").unwrap_or(v)
}
impl Api {
    pub fn new(base: &str) -> Result<Self, Error> {
        let url = Url::parse(base)
            .map_err(|_| Error::local("Некорректный адрес сервера / Invalid server URL"))?;
        if !matches!(url.scheme(), "http" | "https")
            || url.host().is_none()
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
            || url.path() != "/"
        {
            return Err(Error::local("Укажите адрес сервера без пути и пароля / Use a server URL without path or credentials"));
        }
        let client = Client::builder()
            .connect_timeout(Duration::from_secs(3))
            .timeout(Duration::from_secs(8))
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .user_agent("HomeStore-Terminal")
            .build()
            .map_err(|e| Error::local(e.to_string()))?;
        Ok(Self {
            client,
            base: url.as_str().trim_end_matches('/').into(),
            token: None,
            actor: 0,
            name: String::new(),
        })
    }
    fn request(
        &self,
        path: &str,
        query: &[(&str, &str)],
        body: Option<&Value>,
    ) -> Result<Value, Error> {
        let url = format!("{}/api{}", self.base, path);
        let mut req = if let Some(b) = body {
            self.client.post(url).json(b)
        } else {
            self.client.get(url)
        };
        req = req.query(query);
        if let Some(t) = &self.token {
            req = req.bearer_auth(t);
        }
        let res = req.send().map_err(|e| {
            Error::local(if e.is_timeout() {
                "Нет ответа сервера / Server timeout"
            } else {
                "Ошибка соединения / Connection error"
            })
        })?;
        let status = res.status().as_u16();
        let value: Value = res.json().map_err(|_| Error {
            status: None,
            message: "Некорректный ответ сервера / Invalid server response".into(),
            committed: false,
        })?;
        if !(200..300).contains(&status) {
            let committed = status == 422 && value["errors"].get("request_id").is_some();
            let message = value["errors"]
                .as_object()
                .and_then(|o| o.values().next())
                .map(|v| {
                    if let Some(a) = v.as_array() {
                        txt(a.first().unwrap_or(&Value::Null))
                    } else {
                        txt(v)
                    }
                })
                .filter(|s| !s.is_empty())
                .or_else(|| value["message"].as_str().map(safe_text))
                .unwrap_or_else(|| format!("HTTP {status}"));
            return Err(Error {
                status: Some(status),
                message,
                committed,
            });
        }
        Ok(value)
    }
    pub fn get(&self, path: &str, query: &[(&str, &str)]) -> Result<Value, Error> {
        self.request(path, query, None)
    }
    pub fn post(&self, path: &str, body: &Value) -> Result<Value, Error> {
        self.request(path, &[], Some(body))
    }
    pub fn connect(&mut self, allow_http: bool) -> Result<(), Box<dyn std::error::Error>> {
        let session = self.get("/system/session", &[])?;
        let user = if session["single_user_mode"] == true {
            session["user"].clone()
        } else if session["single_user_mode"] == false {
            let url = Url::parse(&self.base)?;
            let local = matches!(
                url.host_str(),
                Some("localhost" | "127.0.0.1" | "[::1]" | "::1")
            );
            if url.scheme() == "http" && !local && !allow_http {
                return Err("Для входа по сети используйте HTTPS или явно разрешите небезопасный HTTP: --allow-insecure-http".into());
            }
            println!("E-mail:");
            let mut email = String::new();
            std::io::stdin().read_line(&mut email)?;
            let password = rpassword::prompt_password("Password / Пароль: ")?;
            let response =
                self.post("/login", &json!({"email":email.trim(),"password":password}))?;
            self.token = response["token"].as_str().map(str::to_owned);
            if self.token.is_none() {
                return Err("Missing login token".into());
            }
            response["user"].clone()
        } else {
            return Err("Unknown session response".into());
        };
        self.actor = user["id"]
            .as_i64()
            .filter(|i| *i > 0)
            .ok_or("Missing user identity")?;
        self.name = txt(&user["name"]);
        Ok(())
    }
}

#[derive(Clone, Debug)]
pub struct Item {
    pub id: i64,
    pub title: String,
    pub code: Option<String>,
    pub quantity: Option<i64>,
    pub place: String,
    pub partial: bool,
    pub coded: bool,
    pub replenish: bool,
    pub writeoff: bool,
    pub store: bool,
}
impl Item {
    pub fn from(v: &Value) -> Option<Self> {
        let p = &v["payload"];
        let store = match v["type"].as_str()? {
            "item" => false,
            "store" => true,
            _ => return None,
        };
        let code = v["code"]
            .as_str()
            .or_else(|| p["code"].as_str())
            .map(str::to_owned);
        Some(Self {
            id: p["id"].as_i64()?,
            title: txt(&p["title"]),
            code,
            quantity: p["quantity"].as_i64(),
            place: txt(&p["store_title"]),
            partial: p["partial_writeoff"] == true,
            coded: p["release_code_on_writeoff"] == true,
            replenish: p["can_replenish"] == true,
            writeoff: p["can_writeoff"] == true,
            store,
        })
    }
    pub fn validate(&self, direction: Direction, quantity: i64) -> Result<(), &'static str> {
        if self.store || self.code.is_none() {
            return Err("Предмет без кода / Item without code");
        }
        if self.partial {
            return Err(
                "Расходуемые свойства: используйте веб-интерфейс / Use web UI for partial stock",
            );
        }
        if quantity < 1 {
            return Err("Количество должно быть положительным / Positive quantity required");
        }
        let before = self.quantity.ok_or("Неизвестный остаток / Unknown stock")?;
        match direction {
            Direction::Replenish if !self.replenish || self.coded => {
                Err("Пополнение недоступно / Replenishment unavailable")
            }
            Direction::Writeoff if !self.writeoff => {
                Err("Списание недоступно / Write-off unavailable")
            }
            Direction::Writeoff if quantity > before || (self.coded && quantity != 1) => {
                Err("Некорректное количество / Invalid quantity")
            }
            Direction::Replenish if before.checked_add(quantity).is_none() => {
                Err("Слишком большое количество / Quantity overflow")
            }
            _ => Ok(()),
        }
    }
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Direction {
    Replenish,
    Writeoff,
}
impl Direction {
    pub fn api(self) -> &'static str {
        match self {
            Self::Replenish => "operation.replenish",
            Self::Writeoff => "operation.writeoff",
        }
    }
}
pub fn matches(v: &Value) -> Vec<Item> {
    if let Some(a) = v["matches"].as_array() {
        a.iter().filter_map(Item::from).collect()
    } else if let Some(a) = data(v).as_array() {
        a.iter().filter_map(Item::from).collect()
    } else {
        Item::from(data(v)).into_iter().collect()
    }
}
#[derive(Serialize, Deserialize)]
pub struct Pending {
    pub server: String,
    pub actor: i64,
    pub body: Value,
}
impl Pending {
    pub fn new(api: &Api, item: &Item, direction: Direction, quantity: i64) -> Result<Self, Error> {
        Self::batch(api, direction, [(item, quantity)])
    }
    pub fn batch<'a>(
        api: &Api,
        direction: Direction,
        rows: impl IntoIterator<Item = (&'a Item, i64)>,
    ) -> Result<Self, Error> {
        let mut payload = Vec::new();
        for (item, quantity) in rows {
            item.validate(direction, quantity)
                .map_err(|why| Error::local(format!("{}: {why}", item.title)))?;
            payload.push(json!({"code":item.code,"item_id":item.id,"quantity":quantity}));
        }
        if payload.is_empty() {
            return Err(Error::local("Список пуст."));
        }
        let mut bytes = [0u8; 16];
        getrandom::getrandom(&mut bytes)
            .map_err(|_| Error::local("Random generator unavailable"))?;
        let key = bytes.iter().map(|b| format!("{b:02x}")).collect::<String>();
        Ok(Self {
            server: api.base.clone(),
            actor: api.actor,
            body: json!({"request_id":key,"type":direction.api(),"payload":payload}),
        })
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn collision_and_rights() {
        let p = json!({"type":"item","code":"12345678","payload":{"id":1,"title":"BD140","quantity":2,"can_writeoff":true,"can_replenish":false}});
        let rows = matches(&json!({"ambiguous":true,"matches":[p,p]}));
        assert_eq!(rows.len(), 2);
        assert!(rows[0].validate(Direction::Writeoff, 1).is_ok());
        assert!(rows[0].validate(Direction::Writeoff, 3).is_err());
        assert!(rows[0].validate(Direction::Replenish, 1).is_err());
        assert!(matches(&json!({"blank":true})).is_empty());
    }
    #[test]
    fn partial_and_coded_are_not_ordinary() {
        let mut item = Item::from(&json!({"type":"item","code":"12345678","payload":{"id":1,"title":"x","quantity":3,"can_writeoff":true,"can_replenish":true,"release_code_on_writeoff":true}})).unwrap();
        assert!(item.validate(Direction::Writeoff, 1).is_ok());
        assert!(item.validate(Direction::Writeoff, 2).is_err());
        assert!(item.validate(Direction::Replenish, 1).is_err());
        item.partial = true;
        assert!(item.validate(Direction::Writeoff, 1).is_err());
    }
}
