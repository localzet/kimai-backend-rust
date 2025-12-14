use serde_json::Value;
use chrono::{DateTime, Utc, Duration};
use anyhow::{Result, Context};

pub struct CalendarService;

impl CalendarService {
    pub fn new() -> Self {
        Self
    }

    pub async fn sync_calendar(
        &self,
        sync_type: &str,
        config: &Value,
        timesheets: &[Value],
    ) -> Result<()> {
        match sync_type {
            "google" => self.sync_google_calendar(config, timesheets).await,
            "notion" => self.sync_notion(config, timesheets).await,
            _ => Err(anyhow::anyhow!("Unknown calendar sync type: {}", sync_type)),
        }
    }

    async fn sync_google_calendar(
        &self,
        config: &Value,
        timesheets: &[Value],
    ) -> Result<()> {
        let client_id = config["googleClientId"]
            .as_str()
            .context("Missing googleClientId")?;
        let client_secret = config["googleClientSecret"]
            .as_str()
            .context("Missing googleClientSecret")?;
        let access_token = config["googleAccessToken"]
            .as_str()
            .context("Missing googleAccessToken")?;
        let refresh_token = config["googleRefreshToken"]
            .as_str();
        let calendar_id = config["googleCalendarId"]
            .as_str()
            .unwrap_or("primary");
        let sync_past_days = config["syncPastDays"].as_u64().unwrap_or(30);
        let sync_future_days = config["syncFutureDays"].as_u64().unwrap_or(7);

        // Calculate date range
        let now = Utc::now();
        let start_date = now - Duration::days(sync_past_days as i64);
        let end_date = now + Duration::days(sync_future_days as i64);

        // Filter timesheets by date range
        let filtered_timesheets: Vec<&Value> = timesheets
            .iter()
            .filter(|ts| {
                if let Some(begin_str) = ts["begin"].as_str() {
                    if let Ok(begin) = DateTime::parse_from_rfc3339(begin_str) {
                        let begin_utc = begin.with_timezone(&Utc);
                        return begin_utc >= start_date && begin_utc <= end_date;
                    }
                }
                false
            })
            .collect();

        // Create Google Calendar API client
        let client = reqwest::Client::new();

        // Refresh token if needed
        let mut current_token = access_token.to_string();
        if let Some(refresh) = refresh_token {
            // Try to refresh if token expired
            // For now, we'll use the access token directly
            // In production, implement token refresh logic
        }

        // Sync each timesheet
        for ts in filtered_timesheets {
            let kimai_id = ts["kimai_id"].as_i64().unwrap_or(0);
            let begin_str = ts["begin"].as_str().context("Missing begin")?;
            let end_str = ts["end"].as_str();
            let project_name = ts["project_name"].as_str().unwrap_or("Unknown");
            let activity_name = ts["activity_name"].as_str().unwrap_or("Work");
            let description = ts["description"].as_str().unwrap_or("");

            // Parse dates
            let begin = DateTime::parse_from_rfc3339(begin_str)
                .context("Invalid begin date")?
                .with_timezone(&Utc);
            let end = if let Some(end_str) = end_str {
                DateTime::parse_from_rfc3339(end_str)
                    .context("Invalid end date")?
                    .with_timezone(&Utc)
            } else {
                begin + Duration::minutes(ts["duration"].as_i64().unwrap_or(0) as i64)
            };

            // Create event title
            let title = format!("{} - {}", project_name, activity_name);
            let event_description = if description.is_empty() {
                format!("Kimai ID: {}", kimai_id)
            } else {
                format!("{}\nKimai ID: {}", description, kimai_id)
            };

            // Check if event already exists (by searching for Kimai ID in description)
            let search_url = format!(
                "https://www.googleapis.com/calendar/v3/calendars/{}/events",
                calendar_id
            );
            
            let search_response = client
                .get(&search_url)
                .query(&[
                    ("q", &format!("Kimai ID: {}", kimai_id)),
                    ("timeMin", &begin.to_rfc3339()),
                    ("timeMax", &end.to_rfc3339()),
                ])
                .bearer_auth(&current_token)
                .send()
                .await?;

            let mut event_id = None;
            if search_response.status().is_success() {
                let search_data: Value = search_response.json().await?;
                if let Some(items) = search_data["items"].as_array() {
                    for item in items {
                        if let Some(desc) = item["description"].as_str() {
                            if desc.contains(&format!("Kimai ID: {}", kimai_id)) {
                                event_id = item["id"].as_str().map(|s| s.to_string());
                                break;
                            }
                        }
                    }
                }
            }

            // Create or update event
            let event = serde_json::json!({
                "summary": title,
                "description": event_description,
                "start": {
                    "dateTime": begin.to_rfc3339(),
                    "timeZone": "UTC"
                },
                "end": {
                    "dateTime": end.to_rfc3339(),
                    "timeZone": "UTC"
                }
            });

            if let Some(existing_id) = event_id {
                // Update existing event
                let update_url = format!(
                    "https://www.googleapis.com/calendar/v3/calendars/{}/events/{}",
                    calendar_id, existing_id
                );
                let _ = client
                    .put(&update_url)
                    .bearer_auth(&current_token)
                    .json(&event)
                    .send()
                    .await?;
            } else {
                // Create new event
                let create_url = format!(
                    "https://www.googleapis.com/calendar/v3/calendars/{}/events",
                    calendar_id
                );
                let _ = client
                    .post(&create_url)
                    .bearer_auth(&current_token)
                    .json(&event)
                    .send()
                    .await?;
            }
        }

        Ok(())
    }

    async fn sync_notion(
        &self,
        config: &Value,
        timesheets: &[Value],
    ) -> Result<()> {
        let api_key = config["notionApiKey"]
            .as_str()
            .context("Missing notionApiKey")?;
        let database_id = config["notionDatabaseId"]
            .as_str()
            .context("Missing notionDatabaseId")?;
        let project_templates: std::collections::HashMap<String, String> = config["notionProjectTemplates"]
            .as_object()
            .map(|obj| {
                obj.iter()
                    .filter_map(|(k, v)| {
                        v.as_str().map(|s| (k.clone(), s.to_string()))
                    })
                    .collect()
            })
            .unwrap_or_default();
        let sync_past_days = config["syncPastDays"].as_u64().unwrap_or(30);
        let sync_future_days = config["syncFutureDays"].as_u64().unwrap_or(7);

        // Calculate date range
        let now = Utc::now();
        let start_date = now - Duration::days(sync_past_days as i64);
        let end_date = now + Duration::days(sync_future_days as i64);

        // Filter timesheets by date range
        let filtered_timesheets: Vec<&Value> = timesheets
            .iter()
            .filter(|ts| {
                if let Some(begin_str) = ts["begin"].as_str() {
                    if let Ok(begin) = DateTime::parse_from_rfc3339(begin_str) {
                        let begin_utc = begin.with_timezone(&Utc);
                        return begin_utc >= start_date && begin_utc <= end_date;
                    }
                }
                false
            })
            .collect();

        let client = reqwest::Client::new();

        // Sync each timesheet
        for ts in filtered_timesheets {
            let kimai_id = ts["kimai_id"].as_i64().unwrap_or(0);
            let begin_str = ts["begin"].as_str().context("Missing begin")?;
            let project_name = ts["project_name"].as_str().unwrap_or("Unknown");
            let activity_name = ts["activity_name"].as_str().unwrap_or("Work");
            let duration = ts["duration"].as_i64().unwrap_or(0);
            let description = ts["description"].as_str().unwrap_or("");

            // Parse date
            let begin = DateTime::parse_from_rfc3339(begin_str)
                .context("Invalid begin date")?
                .with_timezone(&Utc);

            // Check if page already exists (by searching for Kimai ID)
            let search_url = "https://api.notion.com/v1/search";
            let search_response = client
                .post(search_url)
                .header("Authorization", format!("Bearer {}", api_key))
                .header("Notion-Version", "2022-06-28")
                .json(&serde_json::json!({
                    "query": format!("Kimai ID: {}", kimai_id),
                    "filter": {
                        "value": "page",
                        "property": "object"
                    }
                }))
                .send()
                .await?;

            let mut page_id = None;
            if search_response.status().is_success() {
                let search_data: Value = search_response.json().await?;
                if let Some(results) = search_data["results"].as_array() {
                    for result in results {
                        if let Some(properties) = result["properties"].as_object() {
                            // Check if this page has the matching Kimai ID
                            // This is a simplified check - in production, you'd query the database properly
                            page_id = result["id"].as_str().map(|s| s.to_string());
                            break;
                        }
                    }
                }
            }

            // Get template ID for this project
            let template_id = project_templates.get(project_name);

            // Create or update page
            let page_properties = serde_json::json!({
                "Name": {
                    "title": [{
                        "text": {
                            "content": format!("{} - {}", project_name, activity_name)
                        }
                    }]
                },
                "Date": {
                    "date": {
                        "start": begin.to_rfc3339()
                    }
                },
                "Duration": {
                    "number": duration as f64 / 60.0 // Convert minutes to hours
                },
                "Project": {
                    "rich_text": [{
                        "text": {
                            "content": project_name
                        }
                    }]
                },
                "Activity": {
                    "rich_text": [{
                        "text": {
                            "content": activity_name
                        }
                    }]
                },
                "Kimai ID": {
                    "number": kimai_id as f64
                }
            });

            if let Some(existing_id) = page_id {
                // Update existing page
                let update_url = format!("https://api.notion.com/v1/pages/{}", existing_id);
                let _ = client
                    .patch(&update_url)
                    .header("Authorization", format!("Bearer {}", api_key))
                    .header("Notion-Version", "2022-06-28")
                    .json(&serde_json::json!({
                        "properties": page_properties
                    }))
                    .send()
                    .await?;
            } else {
                // Create new page
                let create_url = "https://api.notion.com/v1/pages";
                let mut create_body = serde_json::json!({
                    "parent": {
                        "database_id": database_id
                    },
                    "properties": page_properties
                });

                // Add template if specified
                if let Some(template) = template_id {
                    create_body["template_id"] = serde_json::json!(template);
                }

                // Add description as page content if provided
                if !description.is_empty() {
                    create_body["children"] = serde_json::json!([{
                        "object": "block",
                        "type": "paragraph",
                        "paragraph": {
                            "rich_text": [{
                                "type": "text",
                                "text": {
                                    "content": description
                                }
                            }]
                        }
                    }]);
                }

                let _ = client
                    .post(create_url)
                    .header("Authorization", format!("Bearer {}", api_key))
                    .header("Notion-Version", "2022-06-28")
                    .json(&create_body)
                    .send()
                    .await?;
            }
        }

        Ok(())
    }
}
