{% macro alert_rows(days_back=1) %}
    {% do gannet_cli.log_rows("target_type", target.type) %}
    {% do gannet_cli.log_rows("warehouse_id", gannet_cli.adapter_unique_id()) %}
    {% do gannet_cli.log_rows("get_latest_invocation", gannet_cli.get_latest_invocation()) %}
    {% do gannet_cli.log_rows(
        "pending_alerts", gannet_cli.get_pending_alerts(days_back=days_back)
    ) %}
    {% do gannet_cli.log_rows(
        "last_sent_times", gannet_cli.get_last_alert_sent_times(days_back=days_back)
    ) %}
{% endmacro %}
