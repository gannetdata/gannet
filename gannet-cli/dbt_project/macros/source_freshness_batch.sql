{% macro source_freshness_batch(results, invocation_id, check) %}
    {% if check %}
        {% set allowed = gannet_cli.can_upload_source_freshness(invocation_id) == true %}
        {% do gannet_cli.log_rows("can_upload_source_freshness", allowed) %}
        {% if not allowed %} {% do return(none) %} {% endif %}
    {% endif %}
    {% do gannet_cli.upload_source_freshness(results) %}
{% endmacro %}
