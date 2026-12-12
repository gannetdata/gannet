use super::data::Alert;

const STATUSES: [&str; 7] = [
    "warn",
    "fail",
    "skipped",
    "error",
    "runtime error",
    "partial success",
    "reused",
];
const RESOURCE_TYPES: [&str; 3] = ["test", "model", "source_freshness"];
const DEFAULT_STATUSES: [&str; 4] = ["fail", "error", "runtime error", "warn"];

#[derive(Debug)]
struct Filter {
    values: Vec<String>,
    exclude: bool,
}

impl Filter {
    fn passes<'a>(&self, found: impl IntoIterator<Item = &'a str>) -> bool {
        let among = found
            .into_iter()
            .any(|found| self.values.contains(&found.to_lowercase()));
        among != self.exclude
    }
}

#[derive(Debug)]
pub struct Filters {
    tags: Vec<Filter>,
    owners: Vec<Filter>,
    models: Vec<Filter>,
    statuses: Vec<Filter>,
    resource_types: Vec<Filter>,
}

impl Default for Filters {
    fn default() -> Self {
        Filters {
            tags: Vec::new(),
            owners: Vec::new(),
            models: Vec::new(),
            statuses: vec![default_statuses()],
            resource_types: Vec::new(),
        }
    }
}

fn default_statuses() -> Filter {
    Filter {
        values: DEFAULT_STATUSES.map(str::to_owned).to_vec(),
        exclude: false,
    }
}

impl Filters {
    pub fn from_options(filters: &[String], excludes: &[String]) -> Result<Self, String> {
        let mut all = Filters {
            statuses: Vec::new(),
            ..Filters::default()
        };
        let given = filters.iter().map(|text| (text, false));
        for (text, exclude) in given.chain(excludes.iter().map(|text| (text, true))) {
            let found = ["tags:", "owners:", "models:", "statuses:", "resource_types:"]
                .into_iter()
                .find_map(|name| Some((name, text.split_once(name)?.1)))
                .filter(|(_, values)| !values.is_empty());
            let Some((name, values)) = found else {
                return Err(format!(
                    "a filter is tags:, owners:, models:, statuses: or resource_types: and its values, not {text}"
                ));
            };
            let known: &[&str] = match name {
                "statuses:" => &STATUSES,
                "resource_types:" => &RESOURCE_TYPES,
                _ => &[],
            };
            if let Some(wrong) = values
                .split(',')
                .find(|value| !known.is_empty() && !known.contains(value))
            {
                return Err(format!("{name}{wrong} is not one of {}", known.join(", ")));
            }
            let filter = Filter {
                values: values.split(',').map(str::to_lowercase).collect(),
                exclude,
            };
            match name {
                "tags:" => all.tags.push(filter),
                "owners:" => all.owners.push(filter),
                "models:" => all.models.push(filter),
                "statuses:" => all.statuses.push(filter),
                _ => all.resource_types.push(filter),
            }
        }
        if !all.statuses.iter().any(|filter| !filter.exclude) {
            all.statuses.push(default_statuses());
        }
        Ok(all)
    }

    pub(super) fn matches(&self, alert: &Alert) -> bool {
        if !STATUSES.contains(&alert.status.as_str()) {
            return false;
        }
        let id = alert.model_unique_id.as_deref().unwrap_or_default();
        let models: Vec<&str> = std::iter::once(id)
            .chain(id.match_indices('.').map(|(at, _)| &id[at + 1..]))
            .filter(|name| !name.is_empty())
            .collect();
        let all = |filters: &[Filter], found: &[&str]| filters.iter().all(|f| f.passes(found.iter().copied()));
        all(&self.tags, &words(&alert.tags))
            && all(&self.owners, &words(&alert.owners))
            && all(&self.models, &models)
            && all(&self.statuses, &[&alert.status])
            && all(&self.resource_types, &[alert.resource_type()])
    }
}

fn words(list: &[String]) -> Vec<&str> {
    list.iter().map(String::as_str).collect()
}
